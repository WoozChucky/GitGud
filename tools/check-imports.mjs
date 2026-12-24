// Fails when a program needs the Visual C++ runtime, which is not part of
// Windows: node tools/check-imports.mjs <exe>...
import { readFileSync } from 'node:fs';

/** The DLLs a 64-bit Windows program loads, at its start or on first use. */
function imports(file) {
  const exe = readFileSync(file);
  const header = exe.readUInt32LE(0x3c);
  if (exe.toString('latin1', 0, 2) !== 'MZ' || exe.toString('latin1', header, header + 4) !== 'PE\0\0') throw new Error('not a Windows program');
  const optional = header + 24;
  if (exe.readUInt16LE(optional) !== 0x20b) throw new Error('not a 64-bit program');
  const sections = Array.from({ length: exe.readUInt16LE(header + 6) }, (_, index) => {
    const at = optional + exe.readUInt16LE(header + 20) + index * 40;
    return { address: exe.readUInt32LE(at + 12), size: exe.readUInt32LE(at + 16), offset: exe.readUInt32LE(at + 20) };
  });
  const offset = address => {
    const section = sections.find(({ address: start, size }) => address >= start && address < start + size);
    if (!section) throw new Error('damaged import table');
    return address - section.address + section.offset;
  };
  const names = [];
  // Data directory 1 holds the imports, 13 the delayed ones; `name` is where
  // an entry of `size` bytes keeps the address of the DLL's name.
  for (const [directory, size, name] of [[1, 20, 12], [13, 32, 4]]) {
    const address = exe.readUInt32LE(optional + 112 + directory * 8);
    if (!address) continue;
    for (let at = offset(address); exe.readUInt32LE(at + name); at += size) {
      const start = offset(exe.readUInt32LE(at + name));
      names.push(exe.toString('latin1', start, exe.indexOf(0, start)));
    }
  }
  return names;
}

const files = process.argv.slice(2);
if (!files.length) {
  console.error('usage: node tools/check-imports.mjs <exe>...');
  process.exit(1);
}
for (const file of files) {
  try {
    const found = imports(file).filter(name => /^(vcruntime|msvcp).*\.dll$/i.test(name));
    if (!found.length) { console.log(`ok: ${file}`); continue; }
    console.error(`${file} needs ${found.join(', ')}, which is not part of Windows`);
  } catch (error) {
    console.error(`${file}: ${error.message}`);
  }
  process.exitCode = 1;
}
