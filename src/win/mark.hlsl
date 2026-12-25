// The three programs of Triage Mark for the graphics card. build.rs compiles them.
// Every result is exact, so all cards must give the same one: `k` is a power of two, which makes
// a fused and a separate multiply-add round alike, and the rest is whole numbers.

#define ROOT "UAV(u0), SRV(t0), RootConstants(num32BitConstants=2, b0)"

RWStructuredBuffer<uint4> result : register(u0);
StructuredBuffer<uint4> data : register(t0);
cbuffer Args : register(b0) { uint first; float k; }

#define TWO x = mad(y, k, x); y = mad(x, -k, y);
#define EIGHT TWO TWO TWO TWO

// 64 threads x 128 rounds x 16 steps x 4 lanes x 2 operations.
[RootSignature(ROOT)] [numthreads(64, 1, 1)]
void compute(uint3 id : SV_DispatchThreadID) {
  uint n = id.x & 1023;
  float4 x = uint4(n, n + 1, n + 2, n + 3), y = uint4(3, 5, 7, 11);
  [loop] for (uint i = 0; i < 128; i++) { EIGHT EIGHT }
  result[id.x] = asuint(x) ^ asuint(y.yzwx);
}

// Fills the memory that `read` reads. Here `result` is that memory.
[RootSignature(ROOT)] [numthreads(64, 1, 1)]
void fill(uint3 id : SV_DispatchThreadID) {
  uint at = first + id.x;
  result[at] = (at * 4 + uint4(0, 1, 2, 3)) * 2654435761u;
}

// Each group reads 128 KB in a row, each thread adds up its share.
[RootSignature(ROOT)] [numthreads(64, 1, 1)]
void read(uint3 group : SV_GroupID, uint thread : SV_GroupIndex) {
  uint at = first + group.x * 8192;
  uint4 sum = 0;
  [loop] for (uint i = 0; i < 128; i++) sum += data[at + i * 64 + thread];
  result[at / 128 + thread] = sum;
}
