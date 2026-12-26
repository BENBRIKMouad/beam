// Every pass draws one full-screen triangle.
struct Vertex { float4 pos : SV_Position; float2 uv : TEXCOORD; };

Vertex vs_full(uint id : SV_VertexID) {
    Vertex v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.pos = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}

SamplerState linear_clamp : register(s0);

// ---- Resizing --------------------------------------------------------------

// Lanczos with three lobes. Of all usual filters, it keeps small text the sharpest. This is
// 3 * sin(pi x) * sin(pi x / 3) / (pi x)^2, but with a polynomial, because a sine takes some graphics chips very long.
float lanczos(float x) {
    float t = x * x * 1.0966227;
    if (t >= 9.8696044) return 0;
    float s = 1 + t * (-1 / 6.0 + t * (1 / 120.0 + t * (-1 / 5040.0 + t * (1 / 362880.0 - t / 39916800.0))));
    s *= s;
    return s * (1 - 4 / 3.0 * t * s);
}

// Goes over all pixels of a line that count for the point `at`, in pixels. One pixel of the result stands for `per` of
// them, so when the picture shrinks, the filter covers more of them and nothing flickers or breaks up. `LOOK(i)` has to
// give the colour of a pixel. The result stays between the pixels right beside it, because the filter would draw halos
// around letters otherwise. First each row is resized, and then each column of that: all at once takes several times as
// long.
#define RESIZE(result, at, per, LOOK)                                                        \
    {                                                                                        \
        float spot = at, wide = max(per, 1);                                                 \
        int from = int(ceil(spot - 0.5 - 3 * wide)), to = int(floor(spot - 0.5 + 3 * wide)); \
        float3 sum = 0, low = 1e6, high = -1e6;                                              \
        float all_of_it = 0;                                                                 \
        [loop] for (int i = from; i <= to; i++) {                                            \
            float off = (i + 0.5 - spot) / wide, weight = lanczos(off);                      \
            float3 one = LOOK(i);                                                            \
            sum += weight * one;                                                             \
            all_of_it += weight;                                                             \
            if (abs(off) < 1) {                                                              \
                low = min(low, one);                                                         \
                high = max(high, one);                                                       \
            }                                                                                \
        }                                                                                    \
        result = clamp(sum / all_of_it, low, high);                                          \
    }

// What a pass that resizes the columns gets: rows that already have their new length.
Texture2D<float4> rows : register(t2);
#define ROW(i) rows.Load(int3(column, clamp(i, 0, last.y), 0)).rgb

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
// `pixel` is one pixel of the result in the same measure, and it has to be one of ours too. `shift` goes to the side by so
// many of them, and `which` picks one of two colours. To resize a picture first, one pixel of the result stands for `per`
// of ours.
cbuffer Convert : register(b0) { float2 used; float2 pixel; float2 shift; float white; float which; float2 per; };

// With HDR on, Windows hands over linear light, in which plain white is `white`. Without, it is 0.
float3 tone(float3 c) {
    if (white == 0) return c;
    // Up to plain white, everything looks the way it does without HDR. What is brighter keeps its
    // hue and fades to white.
    c = max(c / white, 0);
    float top = max(c.r, max(c.g, c.b));
    if (top > 1) c = lerp(1, c / top, 1 / top);
    return c <= 0.0031308 ? 12.92 * c : 1.055 * pow(c, 1 / 2.4) - 0.055;
}

float3 colour(float2 uv) { return tone(rgb.Sample(linear_clamp, uv).rgb); }

// Pictures of another size go through these two first.
#define SOURCE(i) tone(rgb.Load(int3(clamp(i, 0, last.x), at.y, 0)).rgb)

float4 ps_rows(Vertex v) : SV_Target {
    float2 size;
    rgb.GetDimensions(size.x, size.y);
    size = round(size * used);
    int2 last = int2(size) - 1;
    float2 at = v.uv * size;
    float3 c;
    RESIZE(c, at.x, per.x, SOURCE)
    return float4(c, 1);
}

float4 ps_columns(Vertex v) : SV_Target {
    float2 size;
    rows.GetDimensions(size.x, size.y);
    int2 last = int2(size) - 1;
    int column = int(v.pos.x);
    float3 c;
    RESIZE(c, v.uv.y * size.y, per.y, ROW)
    return float4(c, 1);
}

float luma(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }

float2 tint(float3 c) {
    float y = luma(c);
    return (128 + 224 * float2((c.b - y) / 1.8556, (c.r - y) / 1.5748)) / 255;
}

float ps_y(Vertex v) : SV_Target { return (16 + 219 * luma(colour(v.uv * used))) / 255; }

// Chroma sits on the left luma column of each 2x2 block: a 1-2-1 filter from two bilinear taps.
float2 ps_uv(Vertex v) : SV_Target {
    return tint(0.5 * (colour(v.uv * used - float2(pixel.x, 0)) + colour(v.uv * used)));
}

// Pictures with full colours are twice as high. Usual video has one colour for four pixels. Here it is that of the top
// left one, and those of the three others are in the half below: on the left the blue of every second column, on the
// right its red, and for the columns in between both, where a picture keeps its colours. All cards can handle that.
float2 ps_tint(Vertex v) : SV_Target { return tint(colour(v.uv * used + shift * pixel)); }
float ps_tint_one(Vertex v) : SV_Target {
    float2 both = tint(colour(v.uv * used + shift * pixel));
    return which == 0 ? both.x : both.y;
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
// `size` is that part in pixels, and one pixel of the window stands for `scale` of them.
cbuffer Show : register(b0) { float2 visible; float2 tex_pixel; float2 size; float2 scale; };

float4 to_rgb(float y, float2 c) {
    y = (y * 255 - 16) / 219;
    c = (c * 255 - 128) / 224;
    float r = y + 1.5748 * c.y;
    float b = y + 1.8556 * c.x;
    return float4(r, (y - 0.2126 * r - 0.0722 * b) / 0.7152, b, 1);
}

float2 colours_at(float2 uv) {
    float2 q = min(uv * visible + float2(0.5 * tex_pixel.x, 0), visible - tex_pixel);
    return plane_uv.Sample(linear_clamp, float3(q, 0));
}

float4 ps_show(Vertex v) : SV_Target {
    float2 p = min(v.uv * visible, visible - 0.5 * tex_pixel);
    return to_rgb(plane_y.Sample(linear_clamp, float3(p, 0)), colours_at(v.uv));
}

// In another size, the brightness is resized first. The eye does not see how sharp the colours are.
#define GREY(i) plane_y.Load(int4(clamp(i, 0, last.x), at.y, 0, 0)).xxx

float4 ps_show_rows(Vertex v) : SV_Target {
    int2 last = int2(size) - 1;
    float2 at = v.uv * size;
    float3 c;
    RESIZE(c, at.x, scale.x, GREY)
    return float4(c, 1);
}

float4 ps_show_columns(Vertex v) : SV_Target {
    int2 last = int2(size) - 1;
    int column = int(v.uv.x * size.x / scale.x);
    float3 c;
    RESIZE(c, v.uv.y * size.y, scale.y, ROW)
    return to_rgb(c.x, colours_at(v.uv));
}

// The same for a picture with full colours. See `ps_tint` for where they are.
float3 all_of(int2 p) {
    int2 half_size = int2(size) / 2, q = p / 2;
    float y = plane_y.Load(int4(p, 0, 0));
    if ((p.x & 1) == 0) return float3(y, plane_uv.Load(int4(q.x, q.y + (p.y & 1) * half_size.y, 0, 0)));
    int below = int(size.y) + p.y;
    return float3(y, plane_y.Load(int4(q.x, below, 0, 0)), plane_y.Load(int4(q.x + half_size.x, below, 0, 0)));
}
#define ALL(i) all_of(int2(clamp(i, 0, last.x), at.y))

float4 ps_full(Vertex v) : SV_Target {
    float3 c = all_of(int2(v.uv * size));
    return to_rgb(c.x, c.yz);
}

float4 ps_full_rows(Vertex v) : SV_Target {
    int2 last = int2(size) - 1;
    float2 at = v.uv * size;
    float3 c;
    RESIZE(c, at.x, scale.x, ALL)
    return float4(c, 1);
}

float4 ps_full_columns(Vertex v) : SV_Target {
    int2 last = int2(size) - 1;
    int column = int(v.uv.x * size.x / scale.x);
    float3 c;
    RESIZE(c, v.uv.y * size.y, scale.y, ROW)
    return to_rgb(c.x, c.yz);
}
