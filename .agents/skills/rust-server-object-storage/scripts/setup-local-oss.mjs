// Standalone, run with Node.js and Docker Compose from a local development directory.
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import https from 'node:https';

const [name, action, ...args] = process.argv.slice(2);
const project = 'local-oss-' + name;
const directory = path.resolve(project);
const file = leaf => path.join(directory, leaf);
const docker = (...argv) => execFileSync('docker', argv, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }).trim();
const compose = (...argv) => docker('compose', '-p', project, '-f', file('compose.yaml'), ...argv);

function requireLocalDocker() {
  const host = (!process.env.DOCKER_CONTEXT && process.env.DOCKER_HOST)
    || docker('context', 'inspect', '--format', '{{.Endpoints.docker.Host}}');
  if (!/^(unix|npipe):\/\//u.test(host)) throw new Error('请选择本机 Docker');
}

function initialize(port) {
  if (!/^[1-9]\d{3,4}$/u.test(port) || Number(port) < 1024 || Number(port) > 65535) {
    throw new Error('本机端口须为 1024–65535');
  }
  requireLocalDocker();
  const filter = 'label=com.docker.compose.project=' + project;
  if (existsSync(directory) || docker('ps', '-aq', '--filter', filter) || docker('volume', 'ls', '-q', '--filter', filter)) {
    throw new Error('同名目录、容器或卷已存在。请在原工作目录使用 ' + name + ' up 或换名');
  }
  mkdirSync(directory, { mode: 0o700 });
  const write = (leaf, data) => writeFileSync(file(leaf), data + '\n', { mode: 0o600, flag: 'wx' });
  write('.gitignore', '*');
  write('.dockerignore', String.raw`*
!Dockerfile
!start.rb
!probe.rb`);
  write('Dockerfile', String.raw`FROM ruby:3.3-slim-bookworm@sha256:744c94e7385039298982293fbca6c837213440f3e9e684bd7449c37feafbfa82
WORKDIR /srv/emulator
ADD --checksum=sha256:5eb3a085d255ed3b7cac16797ddc5fbd0c4de837bcccf74ddd89c6613ef06b0e https://codeload.github.com/aliyun/oss-emulator/tar.gz/26385a3dd2ee697861d39ff813cd419b87e3019b /tmp/oss.tgz
ADD --checksum=sha256:e3a9e55fe857e44859ce104a84675ab6e8cd59c650a49106a05f55f136425e73 https://rubygems.org/gems/thor-1.5.0.gem /tmp/thor-1.5.0.gem
ADD --checksum=sha256:497918d2f9dca528fdca4b88d84e4ef4387256d984b8154e9d5d3fe5a9c8835f https://rubygems.org/gems/builder-3.3.0.gem /tmp/builder-3.3.0.gem
ADD --checksum=sha256:beb4a15fc474defed24a3bda4ffd88a490d517c9e4e6118c3edce59e45864131 https://rubygems.org/gems/webrick-1.9.2.gem /tmp/webrick-1.9.2.gem
ADD --checksum=sha256:ba00c7031849b0b8a9f5d950da713c806fef2aee7e74e8f44f1320d9b261d510 https://rubygems.org/gems/rexml-3.5.3.gem /tmp/rexml-3.5.3.gem
RUN tar -xzf /tmp/oss.tgz --strip-components=1 \
    && gem install --local --no-document /tmp/*.gem \
    && rm /tmp/oss.tgz /tmp/*.gem \
    && mkdir -p /srv/data /srv/certs /srv/log \
    && chown 10001:10001 /srv/data /srv/certs /srv/log
COPY --chown=10001:10001 --chmod=0400 start.rb probe.rb ./
USER 10001:10001
EXPOSE 8443
ENTRYPOINT ["ruby", "start.rb"]`);
  write('start.rb', String.raw`# The signing key for the local CA lives only in this process.
require 'openssl'
require 'securerandom'
require 'digest/md5'

def certificate(subject, key, issuer: nil, authority_key: nil)
  cert = OpenSSL::X509::Certificate.new
  cert.version = 2
  cert.serial = SecureRandom.random_number(2**128) + 1
  cert.subject = OpenSSL::X509::Name.parse("/CN=#{subject}")
  cert.issuer = issuer ? issuer.subject : cert.subject
  cert.public_key = key.public_key
  cert.not_before = Time.now - 3600
  cert.not_after = Time.now + 365*24*3600
  ext = OpenSSL::X509::ExtensionFactory.new
  ext.subject_certificate = cert
  ext.issuer_certificate = issuer || cert
  cert.add_extension(ext.create_extension('basicConstraints', issuer ? 'CA:FALSE' : 'CA:TRUE,pathlen:0', true))
  cert.add_extension(ext.create_extension('keyUsage', issuer ? 'digitalSignature,keyEncipherment' : 'keyCertSign,cRLSign', true))
  cert.add_extension(ext.create_extension('subjectKeyIdentifier', 'hash'))
  if issuer
    cert.add_extension(ext.create_extension('extendedKeyUsage', 'serverAuth'))
    cert.add_extension(ext.create_extension('subjectAltName',
      'IP:127.0.0.1,DNS:localhost,DNS:oss.localhost,DNS:${name}.oss.localhost'))
  end
  cert.sign(authority_key || key, OpenSSL::Digest.new('SHA256'))
end

ca_path, cert_path, key_path = %w[ca.crt server.crt server.key].map { |f| "/srv/certs/#{f}" }
if ![ca_path, cert_path, key_path].all? { |p| File.file?(p) } ||
   OpenSSL::X509::Certificate.new(File.read(cert_path)).not_after < Time.now + 86400
  ca_key = OpenSSL::PKey::RSA.new(2048)
  ca = certificate('Local OSS test CA', ca_key)
  key = OpenSSL::PKey::RSA.new(2048)
  cert = certificate('oss.localhost', key, issuer: ca, authority_key: ca_key)
  File.write(key_path, key.to_pem, perm: 0600)
  File.write(ca_path, ca.to_pem)
  File.write(cert_path, cert.to_pem)
end

# The pinned emulator treats a virtual-host PUT's object key as its command.
# Route this bucket through its working path-style parser for all operations.
$LOAD_PATH.unshift(File.join(__dir__, 'lib'))
require 'emulator/cmdline'
module LocalBucket
  def parse
    if @request['Host'].to_s.split(':').first == '${name}.oss.localhost'
      @request.header['host'] = ['127.0.0.1']
      @path = '/${name}' + @path
      @path_length = @path.size
    end
    super
  end
end
OssEmulator::Request.prepend(LocalBucket)

# OpenDAL checks the response length, including for partial reads.
module ObjectLength
  def response_get_object_by_chunk(response, dataset)
    super
    response['Content-Length'] = dataset.fetch(:bytes_to_read, dataset[:size]).to_s
  end
end
OssEmulator::OssResponse.singleton_class.prepend(ObjectLength)
OssEmulator::CommandLine.start(['server', '-r', '/srv/data', '-a', '0.0.0.0', '-p', '8443',
                               '-H', 'oss.localhost', '-L', 'warn', '--sslcert', cert_path, '--sslkey', key_path])`);
  write('probe.rb', String.raw`require 'net/http'
require 'openssl'
http = Net::HTTP.new('127.0.0.1', 8443, nil)
http.use_ssl = true
http.verify_mode = OpenSSL::SSL::VERIFY_PEER
http.ca_file = '/srv/certs/ca.crt'
http.open_timeout = 2
http.read_timeout = 2
bucket = '/${name}/'
http.start do |client|
  list = client.get(bucket + '?max-keys=1')
  if list.code == '404'
    client.put(bucket, '').value
  else
    list.value
  end
  location = client.get(bucket + '?location')
  location.value
  abort 'Unexpected bucket region' unless location.body.include?('<LocationConstraint>oss-cn-hangzhou</LocationConstraint>')
end`);
  write('compose.yaml', String.raw`name: local-oss-${name}
services:
  oss:
    build: .
    ports:
      - "127.0.0.1:${port}:8443"
    networks:
      default:
        aliases: ["oss.localhost", "${name}.oss.localhost"]
    volumes:
      - objects:/srv/data
      - certificates:/srv/certs
    read_only: true
    tmpfs:
      - /tmp:uid=10001,gid=10001,mode=0700
      - /srv/log:uid=10001,gid=10001,mode=0700
    cap_drop: [ALL]
    security_opt:
      - no-new-privileges:true
    healthcheck:
      test: ["CMD", "ruby", "probe.rb"]
      interval: 10s
      timeout: 4s
      retries: 5
      start_period: 8s
      start_interval: 1s
volumes:
  objects:
  certificates:`);
  console.log('已创建 ' + directory + '，后续使用 ' + name + ' up、check 或 down');
}

function run(env) {
  const child = spawnSync(args[0], args.slice(1), { stdio: 'inherit', env });
  if (child.error) throw child.error;
  process.exitCode = child.status ?? 1;
}

function port() {
  const binding = compose('port', 'oss', '8443');
  if (!/^127\.0\.0\.1:\d+$/u.test(binding)) throw new Error('OSS 必须只绑定到 127.0.0.1');
  return binding.split(':')[1];
}

function runClient() {
  const ca = file('local-oss-ca.crt');
  if (!existsSync(ca)) throw new Error('请先执行 up');
  const env = {
    ...process.env,
    BIFANG_STORAGE_ENDPOINT: 'https://oss.localhost:' + port(), BIFANG_STORAGE_BUCKET: name,
    BIFANG_STORAGE_ACCESS_KEY_ID: 'local-only', BIFANG_STORAGE_ACCESS_KEY_SECRET: 'local-only',
    BIFANG_STORAGE_REGION: 'cn-hangzhou', BIFANG_STORAGE_CA_FILE: ca,
  };
  delete env.BIFANG_STORAGE_SECURITY_TOKEN;
  run(env);
}

async function check() {
  const options = {
    host: '127.0.0.1', port: port(), ca: readFileSync(file('local-oss-ca.crt')),
    rejectUnauthorized: true, agent: false, timeout: 10000,
  };
  const host = name + '.oss.localhost';
  // Connect to loopback even if the host resolver does not support *.localhost.
  function request(method, path, { body, virtual = false, headers } = {}) {
    const extra = virtual ? { servername: host, headers: { Host: host + ':' + options.port, ...headers } } : {};
    return new Promise((resolve, reject) => {
      const req = https.request({ ...options, ...extra, method, path }, response => {
        let text = '';
        response.setEncoding('utf8');
        response.on('data', chunk => { text += chunk; });
        response.on('error', reject);
        response.on('end', () => resolve({ status: response.statusCode, text, length: response.headers['content-length'] }));
      });
      req.on('timeout', () => req.destroy(new Error('OSS 请求超时')));
      req.on('error', reject);
      req.end(body);
    });
  }

  const bucket = '/' + name + '/';
  for (const virtual of [false, true]) {
    const location = await request('GET', (virtual ? '/' : bucket) + '?location', { virtual });
    assert.equal(location.status, 200);
    assert.ok(location.text.includes('<LocationConstraint>oss-cn-hangzhou</LocationConstraint>'));
  }
  const key = 'checks/' + randomUUID() + '.txt';
  const object = bucket + key;
  const payload = 'Local OSS check ' + key;
  assert.equal((await request('GET', object)).status, 404);
  const virtual = { virtual: true };
  assert.equal((await request('PUT', '/' + key, { ...virtual, body: payload })).status, 200);
  try {
    assert.equal((await request('HEAD', object)).status, 200);
    assert.deepEqual(await request('GET', '/' + key, virtual),
      { status: 200, text: payload, length: String(Buffer.byteLength(payload)) });
    assert.deepEqual(await request('GET', '/' + key, { ...virtual, headers: { Range: 'bytes=1-3' } }),
      { status: 206, text: payload.slice(1, 4), length: '3' });
    const list = await request('GET', '/?prefix=' + key, virtual);
    assert.equal(list.status, 200);
    assert.ok(list.text.includes('<Key>' + key + '</Key>'));
  } finally {
    assert.ok([200, 204].includes((await request('DELETE', '/' + key, virtual)).status), '请检查临时对象 ' + key);
  }
  assert.equal((await request('GET', object)).status, 404);
  console.log('OSS HTTPS、地域、上传、HEAD、下载、列表、删除和 404 检查通过，桶地址 https://' + host + ':' + options.port);
}

async function main() {
  if (!name || !/^[a-z0-9][a-z0-9-]{1,61}[a-z0-9]$/u.test(name)) {
    throw new Error('本地专用桶名须为 3–63 位小写字母、数字或内嵌短横线');
  }
  const create = /^\d+$/u.test(action) && !args.length;
  if (create) initialize(action);
  else if ((['up', 'down', 'check'].includes(action) && !args.length) || (action === 'run' && args.length)) {
    requireLocalDocker();
  } else {
    throw new Error('用法  node setup-local-oss.mjs <桶名> <端口> | up | down | check | run <应用命令>');
  }
  if (action === 'down') return compose('down');
  if (action === 'run') return runClient();
  if (action !== 'check') {
    compose('up', '-d', '--wait', '--wait-timeout', '60', ...(create ? ['--build'] : []));
    const ca = compose('exec', '-T', 'oss', 'cat', '/srv/certs/ca.crt');
    writeFileSync(file('local-oss-ca.crt'), ca + '\n', { mode: 0o600 });
  }
  await check();
}

try {
  await main();
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
