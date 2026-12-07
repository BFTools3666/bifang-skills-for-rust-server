import { readFileSync } from 'node:fs';
import { isIP } from 'node:net';

const { fields } = JSON.parse(readFileSync(new URL('../references/creation-form.json', import.meta.url), 'utf8'));
const optionValues = field => field.options.map(option => option.value);
const noCredentials = '仅接受无凭据、无查询参数及无片段的地址';
const endpointPattern = /^(\[[0-9a-f:.]+\]|[a-z0-9_.-]+):([0-9]{1,5})$/iu;
const mqGroupProviders = ['kafka', 'nats', 'rocketmq'];
const mqTlsProviders = ['kafka', 'rocketmq'];

function validHostPort(value, ipOnly = false) {
  const match = endpointPattern.exec(value);
  if (!match) return false;
  const [, host, port] = match;
  const ip = isIP(host.startsWith('[') ? host.slice(1, -1) : host);
  return Number(port) > 0 && Number(port) <= 65535 &&
    (!host.startsWith('[') || ip === 6) && (!ipOnly || Boolean(ip));
}

function connectionUrl(value, schemes, validPath) {
  const parsed = URL.parse(value);
  return parsed && schemes.includes(parsed.protocol) && parsed.hostname &&
    !parsed.username && !parsed.password && !/[@?#\\\s]/u.test(value) &&
    validPath(parsed.pathname);
}

function validateText(id, value, selected) {
  if (typeof value !== 'string' || !value.trim() || value !== value.trim() ||
      value.length > 1024 || /[\u0000-\u001f\u007f]/u.test(value)) {
    throw new Error('Rust Server 的 ' + id + ' 应为有效的单行文本');
  }
  if (id === 'redisUrl' && !connectionUrl(value, ['redis:', 'rediss:'], pathname => /^(?:\/\d*)?$/u.test(pathname))) {
    throw new Error('Rust Server 的 redisUrl ' + noCredentials + '，使用 redis:// 或 rediss:// 并可指定数据库编号');
  }
  if (id === 'redisKeyPrefix' && !/^[a-zA-Z0-9._-]{1,128}$/u.test(value)) {
    throw new Error('Rust Server 的 redisKeyPrefix 应为 1–128 个 ASCII 字母、数字、点、下划线或连字符');
  }
  if (id === 'grpcListenAddr' && !validHostPort(value, true)) {
    throw new Error('Rust Server 的 grpcListenAddr 应为 IPv4:端口或 [IPv6]:端口');
  }
  if (id === 'mqAddress') {
    const { serverMq } = selected;
    const valid = serverMq === 'rabbitmq'
      ? connectionUrl(value, ['amqp:', 'amqps:'], () => true)
      : serverMq === 'nats'
        ? connectionUrl(value, ['nats:', 'tls:'], pathname => pathname === '' || pathname === '/')
        : value.split(',').every(address => validHostPort(address.trim()));
    if (!valid) throw new Error('Rust Server 的 mqAddress ' + noCredentials + '，请按所选消息队列填写');
  }
}

export function resolveCreationOptions(options) {
  if (!options || typeof options !== 'object' || Array.isArray(options)) {
    throw new Error('Rust Server 创建参数应为 JSON 对象');
  }
  const unknown = Object.keys(options).filter(key => key !== 'serverLog' && !fields.some(field => field.id === key));
  if (unknown.length) throw new Error('Rust Server 未知创建参数：' + unknown.join('、'));

  const legacyGrpc = Array.isArray(options.serverProtocols) && options.serverProtocols.includes('grpc');
  const legacyMq = options.serverMq !== undefined && options.serverMq !== 'none';
  const input = {
    ...options,
    serverAdvanced: Object.hasOwn(options, 'serverAdvanced') ? options.serverAdvanced : legacyGrpc || legacyMq,
  };
  if (legacyGrpc && input.serverAdvanced === false) throw new Error('Rust Server 的 gRPC 需要开启高级选项');
  if (legacyGrpc && input.serverGrpc === undefined) input.serverGrpc = true;

  const selected = { serverGrpc: false, serverMq: 'none' };
  for (const field of fields) {
    const { id, type, when } = field;
    if (when && !Object.entries(when.answers).every(([key, values]) => values.includes(selected[key]))) {
      if (Object.hasOwn(input, id) && !(id === 'serverMq' && input[id] === 'none')) {
        throw new Error('Rust Server 的 ' + id + ' 仅在对应的配置选项启用时适用');
      }
      continue;
    }
    const value = Object.hasOwn(input, id) ? input[id] : field.default;
    if (value === undefined) continue;

    if (type === 'choice') {
      const allowed = optionValues(field);
      // 已保存的创建请求可显式关闭此前可禁用的能力。
      if (id === 'serverCache' || id === 'serverStorage') allowed.push('none');
      if (!allowed.includes(value)) throw new Error('Rust Server 的 ' + id + ' 请选择 ' + allowed.join('、'));
    } else if (type === 'list') {
      const allowed = optionValues(field);
      if (!Array.isArray(value) || value.length !== new Set(value).size ||
          value.some(item => !allowed.includes(item) && item !== 'graphql' && item !== 'grpc')) {
        throw new Error('Rust Server 的 ' + id + ' 请选择 ' + allowed.join('、') + '，且不能重复');
      }
      selected[id] = allowed.filter(item => value.includes(item));
      continue;
    } else if (type === 'boolean') {
      if (typeof value !== 'boolean') throw new Error('Rust Server 的 ' + id + ' 应为布尔值');
    } else {
      validateText(id, value, selected);
    }
    selected[id] = value;
  }

  const serverLog = Object.hasOwn(options, 'serverLog') ? options.serverLog : 'both';
  if (!['console', 'file', 'both'].includes(serverLog)) throw new Error('Rust Server 的 serverLog 无效');
  return { ...selected, serverLog };
}

export function serverEnvironmentExample(options) {
  const lines = [
    '# 本示例采用 POSIX shell 环境变量赋值语法。',
    '# 将所需的值注入服务进程。凭据和带认证信息的连接串由部署环境提供。',
    'BIFANG_LISTEN_ADDR=127.0.0.1:8080',
  ];
  function setting(name, value) {
    if (value === undefined) {
      lines.push('# ' + name + '=');
      return;
    }
    const text = String(value);
    const literal = /^[a-zA-Z0-9_./:@,-]+$/u.test(text) ? text : "'" + text.replaceAll("'", "'\\''") + "'";
    lines.push(name + '=' + literal);
  }

  if (['postgres', 'mysql', 'mongo'].includes(options.serverDatabase)) setting('BIFANG_DATABASE_URL');
  if (options.serverDatabase === 'mongo') setting('BIFANG_MONGODB_DATABASE');
  if (options.serverCache === 'redis') {
    setting('BIFANG_REDIS_URL', options.redisUrl);
    setting('BIFANG_REDIS_KEY_PREFIX', options.redisKeyPrefix);
  }
  if (options.serverGrpc) setting('BIFANG_GRPC_LISTEN_ADDR', options.grpcListenAddr);
  if (options.serverMq !== 'none') {
    setting('BIFANG_MQ_ADDRESS', options.mqAddress);
    setting('BIFANG_MQ_TOPIC', options.mqTopic);
    if (mqGroupProviders.includes(options.serverMq)) setting('BIFANG_MQ_GROUP', options.mqGroup);
    if (options.serverMq === 'nats') setting('BIFANG_MQ_STREAM', options.mqStream);
    if (options.serverMq === 'rocketmq') setting('BIFANG_MQ_PRODUCER_GROUP', options.mqProducerGroup);
    if (mqTlsProviders.includes(options.serverMq)) {
      setting('BIFANG_MQ_TLS', options.mqTls);
      setting('BIFANG_MQ_USERNAME');
      setting('BIFANG_MQ_PASSWORD');
    }
  }
  if (options.serverStorage === 'local') setting('BIFANG_STORAGE_LOCAL_DIR', 'data/storage');
  if (['s3', 'aliyun', 'cos'].includes(options.serverStorage)) {
    setting('BIFANG_STORAGE_ENDPOINT');
    setting('BIFANG_STORAGE_BUCKET');
    setting('BIFANG_STORAGE_ACCESS_KEY_ID');
    setting('BIFANG_STORAGE_ACCESS_KEY_SECRET');
    setting('BIFANG_STORAGE_SECURITY_TOKEN');
    if (options.serverStorage === 's3') setting('BIFANG_STORAGE_REGION', 'us-east-1');
  }
  if (options.serverLog !== 'console') setting('BIFANG_LOG_DIR', 'logs');
  return lines.join('\n') + '\n';
}
