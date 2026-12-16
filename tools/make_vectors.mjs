// Writes tests/vectors.txt, the known answers built into the miner, using Node's scrypt: the call the node makes
// when it checks a block (chain/block.js, powHash). Inputs are derived from a counter, so the file is repeatable.
// usage: node tools/make_vectors.mjs
import { createHash, scryptSync } from 'node:crypto';
import { writeFileSync } from 'node:fs';

const header = seed => {
  const parts = [0, 1, 2, 3].map(i => createHash('sha256').update(`nostra-miner vector ${seed} ${i}`).digest());
  return Buffer.from(Buffer.concat(parts).subarray(0, 117));
};
const withNonce = (bytes, nonce) => {
  const out = Buffer.from(bytes);
  out.writeBigUInt64BE(BigInt.asUintN(64, nonce), 109);
  return out;
};
const line = bytes => `${bytes.toString('hex')} ${scryptSync(bytes, bytes, 32, { N: 4096, r: 8, p: 1 }).toString('hex')}`;

const edges = [0n, 1n, 2n, 2n ** 64n - 1n, 2n ** 64n - 2n];
for (const bit of [7n, 8n, 15n, 16n, 24n, 31n, 32n, 40n, 48n, 53n, 56n, 63n]) edges.push((1n << bit) - 1n, 1n << bit, (1n << bit) + 1n);

const lines = [];
for (let i = 0; i < 1000; i++) lines.push(line(i < edges.length ? withNonce(header(i), edges[i]) : header(i)));
lines.push(line(Buffer.alloc(117, 0)), line(Buffer.alloc(117, 0xff)));
// Windows of 32 consecutive nonces, marked "w": they test the kernel that counts nonces itself.
for (const [k, start] of [0n, 2n ** 32n - 16n, 2n ** 56n - 16n, 2n ** 64n - 16n].entries()) {
  for (let i = 0n; i < 32n; i++) lines.push(`w ${line(withNonce(header(`window ${k}`), start + i))}`);
}
writeFileSync(new URL('../tests/vectors.txt', import.meta.url), `${lines.join('\n')}\n`);
console.log(`${lines.length} vectors written`);
