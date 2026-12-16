// scrypt(header, header, N = 4096, r = 8, p = 1, 32) for 117 byte headers, in OpenCL C 1.2.
// LOOKUP_GAP: keep every LOOKUP_GAP-th block of the scratchpad and recompute the others,
// which trades arithmetic for memory. 1 keeps all of it.

#ifndef LOOKUP_GAP
#define LOOKUP_GAP 1
#endif

typedef uchar u8;
typedef uint u32;
typedef ulong u64;

#define N 4096u
#define WORDS 256u // one block: 128 * r bytes
#define HEADER 117u
#define NOT_FOUND 0xffffffffu

// ---- SHA-256 ----

__constant u32 K[64] = {
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2};

typedef struct {
  u32 h[8];
  u32 w[16];
  u32 fill;   // bytes waiting in w
  u64 length; // bytes taken in so far
} Sha;

inline u32 ror(u32 x, int n) { return rotate(x, (u32)(32 - n)); }

void compress(u32 *h, const u32 *block) {
  u32 w[16];
  for (int i = 0; i < 16; i++) w[i] = block[i];
  u32 a = h[0], b = h[1], c = h[2], d = h[3], e = h[4], f = h[5], g = h[6], hh = h[7];
  for (int i = 0; i < 64; i++) {
    if (i >= 16) {
      u32 x = w[(i + 1) & 15], y = w[(i + 14) & 15];
      w[i & 15] += (ror(x, 7) ^ ror(x, 18) ^ (x >> 3)) + w[(i + 9) & 15] + (ror(y, 17) ^ ror(y, 19) ^ (y >> 10));
    }
    u32 t1 = hh + (ror(e, 6) ^ ror(e, 11) ^ ror(e, 25)) + ((e & f) ^ (~e & g)) + K[i] + w[i & 15];
    u32 t2 = (ror(a, 2) ^ ror(a, 13) ^ ror(a, 22)) + ((a & b) ^ (a & c) ^ (b & c));
    hh = g; g = f; f = e; e = d + t1; d = c; c = b; b = a; a = t1 + t2;
  }
  h[0] += a; h[1] += b; h[2] += c; h[3] += d; h[4] += e; h[5] += f; h[6] += g; h[7] += hh;
}

void sha_init(Sha *s) {
  const u32 iv[8] = {0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19};
  for (int i = 0; i < 8; i++) s->h[i] = iv[i];
  for (int i = 0; i < 16; i++) s->w[i] = 0;
  s->fill = 0;
  s->length = 0;
}

void sha_byte(Sha *s, u8 byte) {
  s->w[s->fill >> 2] |= (u32)byte << (24 - 8 * (s->fill & 3));
  s->length++;
  if (++s->fill == 64) {
    compress(s->h, s->w);
    for (int i = 0; i < 16; i++) s->w[i] = 0;
    s->fill = 0;
  }
}

void sha_bytes(Sha *s, const u8 *p, u32 n) {
  for (u32 i = 0; i < n; i++) sha_byte(s, p[i]);
}

// A word as it appears in the digest, in big-endian order.
void sha_word(Sha *s, u32 v) {
  sha_byte(s, v >> 24); sha_byte(s, v >> 16); sha_byte(s, v >> 8); sha_byte(s, v);
}

void sha_end(Sha *s) {
  u64 bits = s->length * 8;
  sha_byte(s, 0x80);
  while (s->fill != 56) sha_byte(s, 0);
  for (int i = 7; i >= 0; i--) sha_byte(s, (u8)(bits >> (8 * i)));
}

inline u32 swap32(u32 v) { return (v >> 24) | ((v >> 8) & 0xff00) | ((v << 8) & 0xff0000) | (v << 24); }

// HMAC-SHA256 with the header as key. A 117 byte key is longer than 64 bytes, so its SHA-256 is used.
void hmac_keys(const u8 *header, Sha *inner, Sha *outer) {
  Sha s;
  sha_init(&s);
  sha_bytes(&s, header, HEADER);
  sha_end(&s);
  sha_init(inner);
  sha_init(outer);
  for (int i = 0; i < 64; i++) {
    u8 key = i < 32 ? (u8)(s.h[i >> 2] >> (24 - 8 * (i & 3))) : 0;
    sha_byte(inner, key ^ 0x36);
    sha_byte(outer, key ^ 0x5c);
  }
}

void hmac_end(Sha *inner, const Sha *outer, u32 *digest) {
  sha_end(inner);
  Sha o = *outer;
  for (int i = 0; i < 8; i++) sha_word(&o, inner->h[i]);
  sha_end(&o);
  for (int i = 0; i < 8; i++) digest[i] = o.h[i];
}

// ---- scrypt ----

#define QR(a, b, c, d) \
  b ^= ror(a + d, 25); c ^= ror(b + a, 23); d ^= ror(c + b, 19); a ^= ror(d + c, 14);

inline void salsa8(u32 *s) {
  u32 x0 = s[0], x1 = s[1], x2 = s[2], x3 = s[3], x4 = s[4], x5 = s[5], x6 = s[6], x7 = s[7];
  u32 x8 = s[8], x9 = s[9], x10 = s[10], x11 = s[11], x12 = s[12], x13 = s[13], x14 = s[14], x15 = s[15];
  for (int i = 0; i < 4; i++) {
    QR(x0, x4, x8, x12) QR(x5, x9, x13, x1) QR(x10, x14, x2, x6) QR(x15, x3, x7, x11)
    QR(x0, x1, x2, x3) QR(x5, x6, x7, x4) QR(x10, x11, x8, x9) QR(x15, x12, x13, x14)
  }
  s[0] += x0; s[1] += x1; s[2] += x2; s[3] += x3; s[4] += x4; s[5] += x5; s[6] += x6; s[7] += x7;
  s[8] += x8; s[9] += x9; s[10] += x10; s[11] += x11; s[12] += x12; s[13] += x13; s[14] += x14; s[15] += x15;
}

// scrypt's BlockMix from `in` to `out`.
void block_mix(const uint4 *in, uint4 *out) {
  uint4 s[4];
  for (int j = 0; j < 4; j++) s[j] = in[60 + j];
  for (int i = 0; i < 16; i++) {
    for (int j = 0; j < 4; j++) {
      s[j] ^= in[i * 4 + j];
    }
    salsa8((u32 *)s);
    int at = ((i >> 1) + (i & 1) * 8) * 4;
    for (int j = 0; j < 4; j++) out[at + j] = s[j];
  }
}

// `v` holds block i of lane `id` at v[(i * lanes + id) * 64], so neighbouring work items write neighbouring blocks.
void romix(uint4 *x, __global uint4 *v, u32 id, u32 lanes) {
  uint4 y[64];
  uint4 *a = x, *b = y;
  const u64 row = (u64)lanes * 64;
  for (u32 i = 0; i < N; i++) {
    if (i % LOOKUP_GAP == 0) {
      __global uint4 *to = v + (i / LOOKUP_GAP) * row + (u64)id * 64;
      for (int k = 0; k < 64; k++) to[k] = a[k];
    }
    block_mix(a, b);
    uint4 *t = a; a = b; b = t;
  }
  for (u32 i = 0; i < N; i++) {
    u32 j = a[60].x & (N - 1);
    __global const uint4 *from = v + (j / LOOKUP_GAP) * row + (u64)id * 64;
#if LOOKUP_GAP == 1
    for (int k = 0; k < 64; k++) a[k] ^= from[k];
#else
    uint4 p[64], q[64];
    uint4 *c = p, *d = q;
    for (int k = 0; k < 64; k++) c[k] = from[k];
    for (u32 n = j % LOOKUP_GAP; n > 0; n--) {
      block_mix(c, d);
      uint4 *t = c; c = d; d = t;
    }
    for (int k = 0; k < 64; k++) a[k] ^= c[k];
#endif
    block_mix(a, b);
    uint4 *t = a; a = b; b = t;
  }
  // N is even, so after two passes of N swaps the result is back in x.
}

// The scratchpad may be spread over up to 4 buffers of `lanes` lanes each, for devices with a small allocation limit.
void pow_hash(const u8 *header, __global uint4 *v, u32 id, u32 lanes, u32 *digest) {
  Sha inner, outer;
  hmac_keys(header, &inner, &outer);
  sha_bytes(&inner, header, HEADER); // the salt, shared by all 32 blocks below

  uint4 x[64];
  u32 *words = (u32 *)x;
  for (u32 i = 1; i <= WORDS / 8; i++) {
    Sha s = inner;
    sha_word(&s, i);
    u32 d[8];
    hmac_end(&s, &outer, d);
    for (int k = 0; k < 8; k++) words[(i - 1) * 8 + k] = swap32(d[k]);
  }

  romix(x, v, id, lanes);

  hmac_keys(header, &inner, &outer);
  for (u32 k = 0; k < WORDS; k++) sha_word(&inner, swap32(words[k]));
  sha_word(&inner, 1);
  hmac_end(&inner, &outer, digest);
}

// ---- entry points ----

#define SCRATCH __global uint4 *v0, __global uint4 *v1, __global uint4 *v2, __global uint4 *v3, u32 lanes
#define PICK(id) __global uint4 *v = id / lanes == 0 ? v0 : id / lanes == 1 ? v1 : id / lanes == 2 ? v2 : v3;

// One header per work item, one 32 byte hash out for each.
__kernel void hash_batch(__global const u8 *headers, u32 count, SCRATCH, __global u32 *out) {
  u32 id = get_global_id(0);
  if (id >= count) return;
  u8 header[HEADER];
  for (u32 i = 0; i < HEADER; i++) header[i] = headers[(u64)id * HEADER + i];
  u32 digest[8];
  PICK(id)
  pow_hash(header, v, id % lanes, lanes, digest);
  for (int i = 0; i < 8; i++) out[id * 8 + i] = swap32(digest[i]);
}

// Nonce start + id for each work item. `target` is 8 words, with the most significant at index 0.
// `found` starts as NOT_FOUND and ends as the lowest id that solved the header.
// `tops` gets the top 64 bits of every hash, so the miner can show its closest try and count near-misses.
__kernel void search(__global const u8 *base, u64 start, u32 count, SCRATCH, __global const u32 *target,
                     volatile __global u32 *found, __global u64 *tops) {
  u32 id = get_global_id(0);
  if (id >= count) return;
  u8 header[HEADER];
  for (u32 i = 0; i < HEADER; i++) header[i] = base[i];
  u64 nonce = start + id;
  for (int i = 0; i < 8; i++) header[HEADER - 8 + i] = (u8)(nonce >> (56 - 8 * i));
  u32 digest[8];
  PICK(id)
  pow_hash(header, v, id % lanes, lanes, digest);
  tops[id] = ((u64)digest[0] << 32) | digest[1];
  for (int i = 0; i < 8; i++) {
    if (digest[i] < target[i]) break;
    if (digest[i] > target[i]) return;
  }
  atomic_min(found, id);
}
