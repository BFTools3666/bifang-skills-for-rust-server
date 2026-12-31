// Standalone, run with Node.js and Docker Compose from a local development directory.
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';

const [name, action, ...args] = process.argv.slice(2);
const project = 'local-redis-' + name;
const directory = path.resolve(project);
const file = leaf => path.join(directory, leaf);
const docker = (...argv) => execFileSync('docker', argv, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }).trim();
const compose = (...argv) => docker('compose', '-p', project, '-f', file('compose.yaml'), ...argv);

function requireLocalDocker() {
  const host = (!process.env.DOCKER_CONTEXT && process.env.DOCKER_HOST)
    || docker('context', 'inspect', '--format', '{{.Endpoints.docker.Host}}');
  if (!/^(unix|npipe):\/\//u.test(host)) throw new Error('请选择本机 Docker');
}

function initialize(port, db = '0') {
  if (!/^[1-9]\d{3,4}$/u.test(port) || Number(port) < 1024 || Number(port) > 65535) {
    throw new Error('本机端口须为 1024–65535');
  }
  if (!/^(?:[0-9]|[1-5][0-9]|6[0-3])$/u.test(db)) throw new Error('Redis 库号须为 0–63');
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
!setup.rb`);
  write('Dockerfile', String.raw`FROM ruby:3.3-slim-bookworm@sha256:744c94e7385039298982293fbca6c837213440f3e9e684bd7449c37feafbfa82
COPY --chmod=0400 setup.rb /setup.rb
ENTRYPOINT ["ruby", "/setup.rb"]`);
  write('setup.rb', String.raw`require 'openssl'
require 'securerandom'
File.umask(0077)
Dir.chdir('/tls')

def cert(key, subject, issuer = nil, signing_key = nil)
  c = OpenSSL::X509::Certificate.new
  c.version = 2
  c.serial = SecureRandom.random_number(2**128) + 1
  c.subject = OpenSSL::X509::Name.parse("/CN=#{subject}")
  c.issuer = issuer ? issuer.subject : c.subject
  c.public_key = key.public_key
  c.not_before = Time.now - 3600
  c.not_after = Time.now + 365 * 86400
  factory = OpenSSL::X509::ExtensionFactory.new
  factory.subject_certificate = c
  factory.issuer_certificate = issuer || c
  add = ->(name, value, critical = false) { c.add_extension(factory.create_extension(name, value, critical)) }
  add.call('basicConstraints', issuer ? 'CA:FALSE' : 'CA:TRUE,pathlen:0', true)
  add.call('keyUsage', issuer ? 'digitalSignature,keyEncipherment' : 'keyCertSign,cRLSign', true)
  add.call('subjectKeyIdentifier', 'hash')
  if issuer
    add.call('extendedKeyUsage', 'serverAuth')
    add.call('subjectAltName', 'IP:127.0.0.1,DNS:localhost,DNS:redis,DNS:redis-${name}')
  end
  c.sign(signing_key || key, OpenSSL::Digest.new('SHA256'))
end

unless %w[ca.crt server.crt server.key].all? { |p| File.file?(p) } &&
       OpenSSL::X509::Certificate.new(File.read('server.crt')).not_after > Time.now + 86400
  ca_key = OpenSSL::PKey::RSA.new(2048)
  ca = cert(ca_key, 'Local Redis ${name} CA')
  key = OpenSSL::PKey::RSA.new(2048)
  leaf = cert(key, 'redis-${name}', ca, ca_key)
  File.write('ca.crt', ca.to_pem)
  File.write('server.key', key.to_pem)
  File.write('server.crt', leaf.to_pem)
end
File.write('password', SecureRandom.hex(32)) unless File.file?('password')
password = File.read('password')
abort 'Invalid password file' unless /\A[0-9a-f]{64}\z/.match?(password)
File.write('redis.conf', "requirepass #{password}\n")
files = %w[ca.crt server.key server.crt password redis.conf]
File.chmod(0600, *files)
File.chown(999, nil, *files)`);
  write('compose.yaml', String.raw`name: local-redis-${name}
services:
  setup:
    build: .
    network_mode: none
    read_only: true
    volumes: ["tls:/tls"]
    security_opt: ["no-new-privileges:true"]
  redis:
    image: redis:7-alpine@sha256:7f7d30b7fdd09467bac58198a1f166dd69789d348d4fe859cccb20e0cf287fbe
    depends_on:
      setup:
        condition: service_completed_successfully
    user: redis
    environment:
      REDIS_DB: "${db}"
    restart: unless-stopped
    command:
      - redis-server
      - /tls/redis.conf
      - --port
      - "0"
      - --tls-port
      - "6379"
      - --tls-cert-file
      - /tls/server.crt
      - --tls-key-file
      - /tls/server.key
      - --tls-ca-cert-file
      - /tls/ca.crt
      - --tls-auth-clients
      - "no"
      - --databases
      - "64"
      - --appendonly
      - "yes"
      - --appendfsync
      - everysec
    ports: ["127.0.0.1:${port}:6379"]
    networks:
      default:
        aliases: ["redis-${name}"]
    volumes:
      - tls:/tls:ro
      - data:/data
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    healthcheck:
      test: ["CMD-SHELL", "REDISCLI_AUTH=$$(cat /tls/password) redis-cli -e --tls --cacert /tls/ca.crt -n ${db} PING | grep -qx PONG"]
      interval: 10s
      timeout: 4s
      start_period: 8s
      start_interval: 1s
      retries: 5
volumes:
  tls:
  data:`);
  console.log('已创建 ' + directory + '，后续使用 ' + name + ' up、check 或 down');
}

function run(env) {
  const child = spawnSync(args[0], args.slice(1), { stdio: 'inherit', env });
  if (child.error) throw child.error;
  process.exitCode = child.status ?? 1;
}

function address() {
  const binding = compose('port', 'redis', '6379');
  if (!/^127\.0\.0\.1:\d+$/u.test(binding)) throw new Error('Redis 必须只绑定到 127.0.0.1');
  return binding;
}

function redis(...argv) {
  return compose('exec', '-T', 'redis', ...argv);
}

function exportClientFiles() {
  const ca = redis('cat', '/tls/ca.crt');
  const password = redis('cat', '/tls/password');
  if (!ca.startsWith('-----BEGIN CERTIFICATE-----') || !/^[0-9a-f]{64}$/u.test(password)) {
    throw new Error('无法导出 Redis 客户端配置');
  }
  mkdirSync(file('private'), { mode: 0o700, recursive: true });
  writeFileSync(file('private/redis-ca.crt'), ca + '\n', { mode: 0o600 });
  writeFileSync(file('private/redis-password'), password, { mode: 0o600 });
}

function runClient() {
  const binding = address();
  const db = redis('printenv', 'REDIS_DB');
  const ca = file('private/redis-ca.crt');
  const password = readFileSync(file('private/redis-password'), 'utf8').trim();
  if (!existsSync(ca) || !/^[0-9a-f]{64}$/u.test(password)) throw new Error('请先执行 up');
  const env = {
    ...process.env,
    REDIS_HOST: '127.0.0.1', REDIS_PORT: binding.split(':')[1], REDIS_DB: db,
    REDIS_TLS: 'true', REDIS_USERNAME: 'default', REDIS_PASSWORD: password, REDIS_CA_FILE: ca,
    BIFANG_REDIS_URL: 'rediss://default:' + password + '@' + binding + '/' + db, BIFANG_REDIS_CA_FILE: ca,
  };
  delete env.REDIS_URL;
  delete env.REDIS_URI;
  run(env);
}

const redisCli = 'export REDISCLI_AUTH="$(cat /tls/password)"\n' +
  'query() { redis-cli -e --raw --tls --cacert /tls/ca.crt -n "$REDIS_DB" "$@"; }';

function check() {
  const binding = address();
  redis('sh', '-ec', redisCli + `
    test "$(query PING)" = PONG
    key="check:$(cat /proc/sys/kernel/random/uuid)"
    test "$(query SET "$key" sample NX EX 30)" = OK
    test "$(query GET "$key")" = sample
    test "$(query DEL "$key")" = 1
    test "$(query EXISTS "$key")" = 0
    test "$(query SET "$key" expiring NX PX 200)" = OK
    sleep 1
    test "$(query EXISTS "$key")" = 0
  `);
  console.log('Redis TLS、认证、读写、删除与过期检查通过，宿主机 ' + binding + '，库号 ' + redis('printenv', 'REDIS_DB'));
}

function main() {
  if (!name || name.length > 40 || !/^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/u.test(name)) {
    throw new Error('项目名须为 1–40 位小写字母、数字或内嵌短横线');
  }
  const create = /^\d+$/u.test(action) && args.length <= 1;
  if (create) initialize(action, args[0]);
  else if ((['up', 'down', 'check'].includes(action) && !args.length) || (['cli', 'run'].includes(action) && args.length)) {
    requireLocalDocker();
  } else {
    throw new Error('用法  node setup-local-redis.mjs <项目名> <端口> [库号] | up | down | check | cli <Redis 命令> | run <应用命令>');
  }
  if (action === 'down') return compose('down');
  if (action === 'run') return runClient();
  if (action === 'cli') {
    console.log(redis('sh', '-ec', redisCli + '\nquery "$@"', 'redis', ...args));
    return;
  }
  if (action !== 'check') {
    compose('up', '-d', '--force-recreate', '--wait', '--wait-timeout', '60', ...(create ? ['--build'] : []));
    exportClientFiles();
  }
  check();
}

try {
  main();
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
