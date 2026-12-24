// Run with: node --test tools/release.test.mjs
import assert from 'node:assert/strict';
import { createHash, generateKeyPairSync, randomBytes, sign } from 'node:crypto';
import { test } from 'node:test';
import { verifySignature } from './release.mjs';

const base64 = value => Buffer.from(value).toString('base64');

/** A throwaway key that signs the way `tauri build` does: minisign files, each in base64. */
function makeKey(id = randomBytes(8)) {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519');
  const raw = publicKey.export({ format: 'der', type: 'spki' }).subarray(-32);
  return {
    id,
    publicKey: base64(`untrusted comment: minisign public key\n${base64(Buffer.concat([Buffer.from('Ed'), id, raw]))}\n`),
    sign(file, comment = 'timestamp:1\tfile:setup.exe\tversion:1.2.3') {
      const signature = sign(null, createHash('blake2b512').update(file).digest(), privateKey);
      const global = sign(null, Buffer.concat([signature, Buffer.from(comment)]), privateKey);
      return base64(`untrusted comment: signature\n${base64(Buffer.concat([Buffer.from('ED'), id, signature]))}\ntrusted comment: ${comment}\n${base64(global)}\n`);
    },
  };
}

const file = Buffer.from('the installer');
const key = makeKey();

test('accepts a file signed with the key', () => {
  verifySignature(file, key.sign(file), key.publicKey);
  verifySignature(file, `${key.sign(file)}\n`, key.publicKey);
});

test('refuses a file with one changed byte', () => {
  const changed = Buffer.from(file);
  changed[0] ^= 1;
  assert.throws(() => verifySignature(changed, key.sign(file), key.publicKey), /does not belong to the file/);
});

test('refuses another key, even one with the same id', () => {
  assert.throws(() => verifySignature(file, makeKey().sign(file), key.publicKey), /another key/);
  assert.throws(() => verifySignature(file, makeKey(key.id).sign(file), key.publicKey), /does not belong to the file/);
});

test('refuses an altered trusted comment', () => {
  const altered = Buffer.from(key.sign(file), 'base64').toString().replace('version:1.2.3', 'version:9.9.9');
  assert.throws(() => verifySignature(file, base64(altered), key.publicKey), /comment/);
});

test('refuses what is not a signature', () => {
  for (const signature of ['', 'nonsense', base64('one\ntwo\nthree\nfour\n')]) {
    assert.throws(() => verifySignature(file, signature, key.publicKey), /not a minisign signature/);
  }
});
