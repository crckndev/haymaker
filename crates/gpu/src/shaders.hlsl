// BGRA to NV12, BT.709, limited range.

Texture2D<float4> source : register(t0);
SamplerState linear_clamp : register(s0);

cbuffer Params : register(b0)
{
    float2 uv_scale; // part of the source texture that holds the picture
    float2 texel;    // one source texel in uv units
    uint2 out_size;  // luma size in pixels
    // On HDR screens, light comes as linear values. This brings the white of normal programs
    // to 1. It is 0 for ordinary pictures.
    float to_white;
    uint pad;
};

static const float3 LUMA = float3(0.182586, 0.614231, 0.062007);
static const float3 CB = float3(-0.100644, -0.338572, 0.439216);
static const float3 CR = float3(0.439216, -0.398942, -0.040274);

// Up to normal white, everything looks the way it does on the screen. What is brighter keeps its
// hue at first and then turns white, like an overexposed photo.
float3 visible(float3 light)
{
    if (to_white <= 0)
        return light;
    light = max(light * to_white, 0);
    float most = max(light.r, max(light.g, light.b));
    if (most > 1)
        light = lerp(light / most, 1, saturate(log2(most) * 0.25));
    return light <= 0.0031308 ? light * 12.92 : 1.055 * pow(light, 1 / 2.4) - 0.055;
}

float3 look(float2 uv) { return visible(source.SampleLevel(linear_clamp, uv, 0).rgb); }

float luma(float3 rgb) { return dot(rgb, LUMA) + 16.0 / 255.0; }
float2 chroma(float3 rgb) { return float2(dot(rgb, CB), dot(rgb, CR)) + 128.0 / 255.0; }

// H.264 places chroma on the left luma column, so average around that column
// instead of around the middle of each 2x2 block.
float2 chroma_at(float2 uv)
{
    float3 a = look(uv);
    float3 b = look(uv - float2(texel.x, 0));
    return chroma((a + b) * 0.5);
}

struct Varying
{
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
};

Varying vs_fullscreen(uint id : SV_VertexID)
{
    float2 t = float2((id << 1) & 2, id & 2);
    Varying o;
    o.uv = t * uv_scale;
    o.pos = float4(t * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}

float ps_luma(Varying i) : SV_Target
{
    return luma(look(i.uv));
}

float2 ps_chroma(Varying i) : SV_Target
{
    return chroma_at(i.uv);
}

RWTexture2D<unorm float> out_luma : register(u0);
RWTexture2D<unorm float2> out_chroma : register(u1);

// Each thread writes one 2x2 luma block and its chroma sample.
[numthreads(8, 8, 1)]
void cs_nv12(uint3 id : SV_DispatchThreadID)
{
    uint2 base = id.xy * 2;
    if (any(base >= out_size))
        return;
    float2 step = uv_scale / float2(out_size);
    [unroll] for (uint y = 0; y < 2; y++)
        [unroll] for (uint x = 0; x < 2; x++)
        {
            uint2 p = base + uint2(x, y);
            float2 uv = (float2(p) + 0.5) * step;
            out_luma[p] = luma(look(uv));
        }
    out_chroma[id.xy] = chroma_at((float2(base) + 1.0) * step);
}
