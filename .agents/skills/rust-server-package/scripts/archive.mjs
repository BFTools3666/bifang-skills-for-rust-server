import { lstatSync, readFileSync, writeFileSync } from 'node:fs';
import { crc32, deflateRawSync, inflateRawSync } from 'node:zlib';

const localMagic = 0x04034b50;
const centralMagic = 0x02014b50;
const endMagic = 0x06054b50;
const maxPayload = 128 * 1024 * 1024;

function directory(entries, offset) {
  const records = entries.flatMap(({ name, fields, mode, start }) => {
    const record = Buffer.alloc(46);
    record.writeUInt32LE(centralMagic, 0);
    record.writeUInt16LE(0x0314, 4);
    fields.copy(record, 6);
    record.writeUInt32LE(((0o100000 | mode) << 16) >>> 0, 38);
    record.writeUInt32LE(start, 42);
    return [record, name];
  });
  const end = Buffer.alloc(22);
  end.writeUInt32LE(endMagic, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(records.reduce((size, record) => size + record.length, 0), 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...records, end]);
}

export function readBounded(file, limit = maxPayload) {
  const stat = lstatSync(file);
  if (!stat.isFile() || !stat.size || stat.size > limit) {
    throw new Error('Rust Server ZIP 输入必须是非空普通文件，并遵守大小上限');
  }
  return readFileSync(file);
}

export function writeZip(file, files) {
  let offset = 0;
  const entries = [];
  const records = [];
  for (const { name, mode, data } of files) {
    const filename = Buffer.from(name);
    const compressed = deflateRawSync(data);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(localMagic, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(8, 8);
    local.writeUInt16LE(33, 12); // A fixed DOS date of 1980-01-01 makes equivalent inputs reproducible.
    local.writeUInt32LE(crc32(data), 14);
    local.writeUInt32LE(compressed.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(filename.length, 26);
    entries.push({ name: filename, fields: local.subarray(4), mode, start: offset });
    records.push(local, filename, compressed);
    offset += local.length + filename.length + compressed.length;
  }
  writeFileSync(file, Buffer.concat([...records, directory(entries, offset)]), { flag: 'wx' });
}

export function readZip(file, expected) {
  const zip = readBounded(file, maxPayload + 1024 * 1024);
  const reject = () => { throw new Error('Rust Server ZIP 条目、大小、校验和或目录不符合构建约定'); };
  let offset = 0;
  const entries = [];
  const files = expected.map(({ name, mode }) => {
    const start = offset;
    if (zip.length - start < 30) reject();
    const header = zip.subarray(start, start + 30);
    if (header.readUInt32LE(0) !== localMagic || header.readUInt16LE(4) !== 20 ||
        header.readUInt16LE(6) !== 0 || header.readUInt16LE(8) !== 8 || header.readUInt16LE(28) !== 0) reject();
    const compressedSize = header.readUInt32LE(18);
    const size = header.readUInt32LE(22);
    const nameStart = start + header.length;
    const contentStart = nameStart + header.readUInt16LE(26);
    const filename = zip.subarray(nameStart, contentStart);
    offset = contentStart + compressedSize;
    if (!size || size > maxPayload || offset > zip.length || !filename.equals(Buffer.from(name))) reject();
    const data = inflateRawSync(zip.subarray(contentStart, offset), { maxOutputLength: size });
    if (data.length !== size || crc32(data) !== header.readUInt32LE(14)) reject();
    entries.push({ name: filename, fields: header.subarray(4), mode, start });
    return data;
  });
  if (!zip.subarray(offset).equals(directory(entries, offset))) reject();
  return files;
}
