// Rebuilds the header of every block of a Nostra network from a public explorer API, and proves each one is exact:
// SHA-256 of "Nostra block v1\n" + header must be the block's id, as in the node (chain/block.js). Prints one header in
// hex per line, ready for `nostra-gpu-miner verify --headers FILE --dump OUT` and then `node tools/check_node.mjs OUT`.
//
// usage: node tools/mainnet_headers.mjs [API] > headers.txt      (API: https://explorer.nostra.sh/api, the mainnet)
//
// header (117 bytes) = version 1 | height 4 | previous 32 | payments 32 | miner 32 | time 8 | nonce 8, big-endian
import { createHash } from 'node:crypto';

const API = process.argv[2] ?? 'https://explorer.nostra.sh/api';
async function get(path) {
  for (let attempt = 1; ; attempt++) {
    const answer = await fetch(`${API}${path}`, { signal: AbortSignal.timeout(15_000) }).catch(error => ({ ok: false, status: error.message }));
    if (answer.ok) return answer.json();
    if (attempt >= 4) throw new Error(`${path}: ${answer.status}`);
    await new Promise(resolve => setTimeout(resolve, 2000 * attempt));
  }
}
const number = (value, bytes) => Buffer.from(BigInt(value).toString(16).padStart(bytes * 2, '0'), 'hex');
const hex = (text, bytes) => {
  const clean = text.replace(/^0x/, '');
  if (!new RegExp(`^[0-9a-f]{${bytes * 2}}$`).test(clean)) throw new Error(`not ${bytes} bytes of hex: ${text}`);
  return Buffer.from(clean, 'hex');
};

const { network, height } = await get('/status');
const lines = new Array(height);
let next = 1;
async function worker() {
  while (next <= height) {
    const at = next++;
    const b = await get(`/blocks/${at}`);
    const header = Buffer.concat([
      Buffer.from([1]), number(b.height, 4), hex(b.previous, 32), hex(b.paymentsHash, 32), hex(b.miner, 32),
      number(b.time, 8), number(b.number, 8),
    ]);
    const id = createHash('sha256').update('Nostra block v1\n').update(header).digest('hex');
    if (id !== b.id) throw new Error(`block ${at}: the rebuilt header gives id ${id}, the explorer says ${b.id}`);
    lines[at - 1] = header.toString('hex');
    if (at % 200 === 0) process.stderr.write(`${at} of ${height}\n`);
  }
}
await Promise.all([worker(), worker(), worker()]); // three at a time, to be polite to the explorer
process.stdout.write(`${lines.join('\n')}\n`);
process.stderr.write(`${network}: ${height} headers rebuilt, each matching its block id\n`);
