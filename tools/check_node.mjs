// Re-hashes a `verify --dump` file with Node's scrypt, the call the chain's node makes (chain/block.js).
// usage: node tools/check_node.mjs target/gpu-results.txt
import { scryptSync } from 'node:crypto';
import { readFileSync } from 'node:fs';

const lines = readFileSync(process.argv[2], 'utf8').trim().split('\n');
let different = 0;
for (const line of lines) {
  const [header, hash] = line.split(' ');
  const bytes = Buffer.from(header, 'hex');
  if (scryptSync(bytes, bytes, 32, { N: 4096, r: 8, p: 1 }).toString('hex') !== hash) different++;
}
console.log(`node scryptSync: ${lines.length} compared, ${different} different`);
process.exit(different || lines.length < 1000 ? 1 : 0);
