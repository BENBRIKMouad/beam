// Every pass draws one full-screen triangle.
struct Vertex { float4 pos : SV_Position; float2 uv : TEXCOORD; };

Vertex vs_full(uint id : SV_VertexID) {
    Vertex v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.pos = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}

SamplerState linear_clamp : register(s0);

// ---- Synthetic source ------------------------------------------------------

cbuffer Synth : register(b0) { uint2 synth_size; uint number; uint synth_pad; };

uint hash(uint3 v) {
    uint h = v.x * 0x8da6b343 ^ v.y * 0xd8163841 ^ v.z * 0xcb1ab31f;
    h ^= h >> 15; h *= 0x2c1b3c6d; h ^= h >> 12; h *= 0x297a2d39; h ^= h >> 15;
    return h;
}

float4 ps_synth(Vertex v) : SV_Target {
    uint2 p = uint2(v.pos.xy);
    // Frame number, then its complement, as 64 cells of 16x16 on the top and bottom rows.
    // Both rows, because split encoding hands each half of the picture to a different encoder.
    if ((p.y < 16 || p.y >= synth_size.y - 16) && p.x < 1024) {
        uint cell = p.x / 16;
        uint bits = cell < 32 ? number : ~number;
        return ((bits >> (cell % 32)) & 1) ? 1 : 0;
    }
    // A block of fresh noise every frame: no encoder can predict it.
    uint2 centre = synth_size / 2;
    if (all(abs(int2(p) - int2(centre)) < int2(synth_size / 10)))
        return float4((hash(uint3(p / 2, number)) >> uint3(0, 8, 16) & 255) / 255.0, 1);
    // Bands of text-like detail scrolling at different speeds.
    uint band = p.y / 180;
    int speed = int(band % 5) * 7 + 6;
    int x = int(p.x) + ((band & 1) ? speed : -speed) * int(number) + 0x1000000;
    uint2 cell = uint2(uint(x) / 24, p.y / 36);
    uint2 dot = uint2((uint(x) % 24) / 3, (p.y % 36) / 4);
    float ink = (hash(uint3(cell, dot.x + dot.y * 8)) & 3) == 0;
    float3 colour = 0.25 + 0.75 * ((hash(uint3(cell, 99)) >> uint3(0, 8, 16) & 255) / 255.0);
    float3 back = 0.12 + 0.1 * sin(float3(0, 2, 4) + v.uv.x * 6 + number * 0.02);
    return float4(lerp(back, colour, ink), 1);
}

// Pure arithmetic, to keep the GPU busy. One draw is a small slice of a frame, as in a game.
float4 ps_work(Vertex v) : SV_Target {
    float3 z = float3(v.uv, synth_size.x * 0.01);
    [loop] for (int i = 0; i < 64; i++)
        z = frac(sin(z.yzx * 12.9898 + z) * 43.5453 + 0.1);
    return float4(z, 1);
}

// ---- RGB to NV12, BT.709 limited range -------------------------------------

Texture2D<float4> rgb : register(t0);
// Captured textures can be larger than the picture in them: `used` is the part that counts.
cbuffer Convert : register(b0) { float2 used; float half_step; float white; };

// With HDR on, Windows hands over linear light, in which plain white is `white`. Without, it is 0.
float3 colour(float2 uv) {
    float3 c = rgb.Sample(linear_clamp, uv).rgb;
    if (white == 0) return c;
    // Up to plain white, everything looks the way it does without HDR. What is brighter keeps its
    // hue and fades to white.
    c = max(c / white, 0);
    float top = max(c.r, max(c.g, c.b));
    if (top > 1) c = lerp(1, c / top, 1 / top);
    return c <= 0.0031308 ? 12.92 * c : 1.055 * pow(c, 1 / 2.4) - 0.055;
}

float luma(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }

float ps_y(Vertex v) : SV_Target {
    return (16 + 219 * luma(colour(v.uv * used))) / 255;
}

float2 ps_uv(Vertex v) : SV_Target {
    // Chroma sits on the left luma column of each 2x2 block: a 1-2-1 filter from two bilinear taps.
    float3 c = 0.5 * (colour(v.uv * used - float2(half_step, 0)) + colour(v.uv * used));
    float y = luma(c);
    return (128 + 224 * float2((c.b - y) / 1.8556, (c.r - y) / 1.5748)) / 255;
}

// In full colour, each kind of colour is a picture of its own, below the bright one.
float ps_u(Vertex v) : SV_Target {
    float3 c = colour(v.uv * used);
    return (128 + 224 * (c.b - luma(c)) / 1.8556) / 255;
}

float ps_v(Vertex v) : SV_Target {
    float3 c = colour(v.uv * used);
    return (128 + 224 * (c.r - luma(c)) / 1.5748) / 255;
}

// A small copy to look at. Each of its pixels stands for many, so it takes 16 looks.
float4 ps_small(Vertex v) : SV_Target {
    float2 right = ddx(v.uv), down = ddy(v.uv);
    float3 sum = 0;
    [unroll] for (int i = 0; i < 16; i++)
        sum += colour((v.uv + right * ((i % 4 - 1.5) / 4) + down * ((i / 4 - 1.5) / 4)) * used);
    return float4(sum / 16, 1);
}

// ---- NV12 to the window ----------------------------------------------------

Texture2DArray<float> plane_y : register(t0);
Texture2DArray<float2> plane_uv : register(t1);
// Decoder textures are padded, so only `visible` of each axis holds picture.
cbuffer Show : register(b0) { float2 visible; float2 tex_pixel; };

float4 rgb_of(float y, float2 c) {
    y = (y * 255 - 16) / 219;
    c = (c * 255 - 128) / 224;
    float r = y + 1.5748 * c.y;
    float b = y + 1.8556 * c.x;
    return float4(r, (y - 0.2126 * r - 0.0722 * b) / 0.7152, b, 1);
}

float4 ps_show(Vertex v) : SV_Target {
    float2 p = v.uv * visible;
    float y = plane_y.Sample(linear_clamp, float3(min(p, visible - 0.5 * tex_pixel), 0));
    float2 q = min(p + float2(0.5 * tex_pixel.x, 0), visible - tex_pixel);
    float2 c = plane_uv.Sample(linear_clamp, float3(q, 0));
    return rgb_of(y, c);
}

// The same in full colour. `visible` is the uppermost of three pictures, and none may shine into the next.
float4 ps_show_vivid(Vertex v) : SV_Target {
    float2 p = clamp(v.uv * visible, 0.5 * tex_pixel, visible - 0.5 * tex_pixel);
    float3 yuv;
    [unroll] for (int i = 0; i < 3; i++)
        yuv[i] = plane_y.Sample(linear_clamp, float3(p.x, p.y + i * visible.y, 0));
    return rgb_of(yuv.x, yuv.yz);
}
