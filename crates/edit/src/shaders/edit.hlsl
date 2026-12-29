// Draws edits. Colors are kept as they are stored in video (gamma-encoded), multiplied with their
// opacity, in 16-bit float pictures the size of the canvas.

cbuffer Constants : register(b0)
{
    float4x4 place;     // from the unit square to clip space
    float4 crop;        // left, top, right, bottom
    float4 a;           // kind, amount, time, rate
    float4 b;           // point x, y, size of a pixel
    float4 color;
    float4 look0;       // exposure, contrast, highlights, shadows
    float4 look1;       // saturation, vibrance, temperature, tint
    float4 look2;       // fade, sharpness, filter, filter amount
    float4 more;        // opacity, corner, aspect, source kind (0 rgb, 1 nv12)
};

Texture2D<float4> tex0 : register(t0);
Texture2D<float4> tex1 : register(t1);
SamplerState smooth_edge : register(s0);

struct Pixel { float4 pos : SV_Position; float2 uv : TEXCOORD0; };

Pixel vs_quad(uint id : SV_VertexID)
{
    float2 corner = float2(id & 1, id >> 1);
    Pixel o;
    o.pos = mul(place, float4(corner, 0, 1));
    o.uv = corner;
    return o;
}

Pixel vs_full(uint id : SV_VertexID)
{
    Pixel o;
    o.uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(o.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}

static const float PI = 3.14159265;

float hash(float2 p) { p = frac(p * float2(123.34, 456.21)); p += dot(p, p + 45.32); return frac(p.x * p.y); }
float2 hash2(float2 p) { return float2(hash(p), hash(p + 17.7)); }
float noise(float2 p)
{
    float2 i = floor(p), f = frac(p); f = f * f * (3 - 2 * f);
    return lerp(lerp(hash(i), hash(i + float2(1, 0)), f.x), lerp(hash(i + float2(0, 1)), hash(i + 1), f.x), f.y);
}
float luma(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }
float2 turn(float2 p, float angle) { float s, c; sincos(angle, s, c); return float2(p.x * c - p.y * s, p.x * s + p.y * c); }

// ---------------------------------------------------------------- color

float3 saturate_by(float3 c, float by) { return lerp(luma(c).xxx, c, by); }
float3 curve(float3 c, float strength) { float3 s = c * c * (3 - 2 * c); return lerp(c, s, strength); }
float3 toned(float3 c, float3 dark, float3 light) { float l = luma(c); return c + (dark - 0.5) * (1 - l) * 0.5 + (light - 0.5) * l * 0.5; }

float3 filtered(float3 c, int kind)
{
    float l = luma(c);
    switch (kind)
    {
    case 1: c = curve(saturate_by(c, 1.45), 0.35); break;                                                     // Vivid
    case 2: c = curve(c, 0.75) * 1.05; c = saturate_by(c, 1.08); break;                                       // Crisp
    case 3: c = toned(curve(c, 0.45), float3(0.38, 0.55, 0.66), float3(0.62, 0.52, 0.38)); break;             // Cinema
    case 4: c = toned(saturate_by(c, 1.1), float3(0.55, 0.46, 0.36), float3(0.68, 0.58, 0.32)); break;        // Gold
    case 5: c = toned(saturate_by(c, 0.78), float3(0.56, 0.48, 0.40), float3(0.64, 0.56, 0.40)) * 1.04; break; // Desert
    case 6: c = toned(saturate_by(c, 0.8), float3(0.40, 0.50, 0.66), float3(0.46, 0.54, 0.62)) + 0.02; break; // Arctic
    case 7: c = toned(curve(saturate_by(c, 1.55), 0.4), float3(0.62, 0.30, 0.78), float3(0.36, 0.62, 0.70)); break; // Neon
    case 8: c = toned(saturate_by(c, 0.6) * 0.72, float3(0.40, 0.48, 0.70), float3(0.44, 0.52, 0.66)); break; // Night
    case 9: c = saturate_by(c, 0.72) * 0.84 + 0.11; break;                                                    // Faded
    case 10: c = toned(curve(saturate_by(c, 0.88), 0.3) * 0.92 + 0.045, float3(0.44, 0.54, 0.52), float3(0.58, 0.53, 0.42)); break; // Film
    case 11: c = toned(curve(saturate_by(c, 1.15), 0.4), float3(0.40, 0.62, 0.36), float3(0.54, 0.66, 0.34)); break; // Toxic
    case 12: c = toned(saturate_by(c, 1.2), float3(0.62, 0.38, 0.62), float3(0.70, 0.52, 0.34)); break;       // Sunset
    case 13: c = curve(curve(l.xxx, 0.9), 0.7); break;                                                        // Noir
    case 14: c = l.xxx; break;                                                                                // Mono
    case 15: c = lerp(float3(0.16, 0.05, 0.36), float3(1.0, 0.80, 0.42), smoothstep(0.05, 0.95, l)); break;   // Duotone
    case 16: { float3 o = l < 0.5 ? 2 * c * l : 1 - 2 * (1 - c) * (1 - l); c = lerp(c, saturate_by(o, 0.6), 0.75); break; } // Bleach
    }
    return saturate(c);
}

float3 looked(float3 c)
{
    c *= exp2(look0.x * 1.6);
    c = (c - 0.5) * (1 + look0.y * (look0.y > 0 ? 0.9 : 0.65)) + 0.5;
    float l = saturate(luma(c));
    c += look0.z * 0.35 * smoothstep(0.45, 1, l) + look0.w * 0.35 * smoothstep(0.55, 0, l);
    c += float3(0.16, 0.02, -0.16) * look1.z + float3(0.08, -0.12, 0.08) * look1.w;
    float most = max(c.r, max(c.g, c.b)), least = min(c.r, min(c.g, c.b));
    c = saturate_by(c, 1 + look1.x + look1.y * (1 - saturate(most - least)));
    c = lerp(c, c * 0.8 + 0.14, look2.x);
    c = saturate(c);
    return look2.z > 0 ? lerp(c, filtered(c, (int)look2.z), look2.w) : c;
}

float3 video(float2 uv)
{
    float y = tex0.Sample(smooth_edge, uv).r;
    float2 c = tex1.Sample(smooth_edge, uv).rg - 0.5;
    y = (y - 16.0 / 255) * 255 / 219; c *= 255.0 / 224;
    return saturate(float3(y + 1.5748 * c.y, y - 0.1873 * c.x - 0.4681 * c.y, y + 1.8556 * c.x));
}

float4 source(float2 uv)
{
    if (more.w > 0.5) return float4(video(uv), 1);
    return tex0.Sample(smooth_edge, uv);
}

// A video, picture, text or shape with its crop, corners and colors.
float4 ps_layer(Pixel i) : SV_Target
{
    float2 span = crop.zw - crop.xy;
    float2 uv = crop.xy + i.uv * span;
    float4 c = source(uv);
    if (look2.y != 0)
    {
        float2 d = b.zw;
        float3 around = (source(uv + float2(d.x, 0)).rgb + source(uv - float2(d.x, 0)).rgb + source(uv + float2(0, d.y)).rgb + source(uv - float2(0, d.y)).rgb) / 4;
        c.rgb = max(0, c.rgb + (c.rgb - around) * look2.y * 1.8);
    }
    if (c.a > 0) c.rgb = looked(c.rgb / c.a) * c.a;
    if (a.x == 28) // chroma key
    {
        float3 k = color.rgb, p = c.rgb;
        float2 kc = float2(k.b - luma(k), k.r - luma(k)), pc = float2(p.b - luma(p), p.r - luma(p));
        // 0 is the key color itself, 1 is gray.
        float near = distance(kc, pc) / max(length(kc), 0.05);
        float keep = smoothstep(a.y * 0.7, a.y * 0.7 + 0.16, near);
        float spill = saturate(dot(normalize(pc + 1e-4), normalize(kc + 1e-4))) * (1 - keep);
        c = float4(lerp(p, luma(p).xxx, spill), 1) * keep * c.a;
    }
    if (more.y > 0)
    {
        float2 half_size = float2(more.z, 1) * 0.5, p = abs((i.uv - 0.5) * float2(more.z, 1));
        float r = more.y * min(half_size.x, half_size.y);
        float2 q = p - half_size + r;
        float d = length(max(q, 0)) + min(max(q.x, q.y), 0) - r;
        c *= saturate(0.5 - d / max(fwidth(d), 1e-5));
    }
    return c * more.x;
}

// ---------------------------------------------------------------- whole pictures

float4 pic(float2 uv) { return tex0.SampleLevel(smooth_edge, uv, 0); }
float4 inside(float2 uv) { return all(uv >= 0) && all(uv <= 1) ? pic(uv) : 0; }
float2 mirrored(float2 uv) { return 1 - abs(1 - abs(uv % 2)); }

float4 blurred(float2 uv, float radius)
{
    // Points on a spiral, turned per pixel, so few samples look soft.
    float4 sum = 0; float all_weights = 0;
    float start = hash(uv * 913.7) * 2 * PI;
    [loop] for (int n = 0; n < 40; n++)
    {
        float t = (n + 0.5) / 40;
        float2 at = turn(float2(sqrt(t), 0), start + n * 2.39996) * radius * float2(b.z / b.w, 1);
        float w = exp(-t * 2);
        sum += pic(uv + at) * w; all_weights += w;
    }
    return sum / all_weights;
}

float4 smeared(float2 uv, float2 way, int count)
{
    float4 sum = 0; float shift = hash(uv * 771.3) - 0.5;
    [loop] for (int n = 0; n < count; n++) sum += pic(uv + way * ((n + 0.5 + shift * 0.8) / count - 0.5));
    return sum / count;
}

float4 effect(float2 uv, float2 pixel)
{
    int kind = (int)a.x; float amount = a.y, time = a.z, rate = a.w;
    float2 middle = 0.5 + b.xy, from = uv - middle;
    float ratio = b.w / b.z; // height of a pixel divided by its width: canvas width / height
    float4 c = pic(uv);
    switch (kind)
    {
    case 1: case 2: case 3: // moves in on the point; the strength is worked out before
        return pic(middle + from / (1 + amount));
    case 4: // Shake: color.xy is the offset, color.z the angle, color.w how much closer
    {
        float2 p = (uv - 0.5) * float2(ratio, 1);
        p = turn(p, color.z) / (1 + color.w) / float2(ratio, 1) + 0.5 + color.xy;
        return smeared(mirrored(p), color.xy * 0.5, 6);
    }
    case 5: { float2 p = turn(from * float2(ratio, 1), amount) / float2(ratio, 1); return pic(mirrored(middle + p)); }
    case 6: return lerp(c, float4(color.rgb, 1) * max(c.a, 0.999), amount);
    case 7: return lerp(c, float4(0, 0, 0, c.a), amount * step(0.5, frac(time * 9 * rate)));
    case 8: // Color split
    {
        float2 d = (from * 0.9 + float2(0.35, 0)) * amount * 0.035;
        return float4(pic(uv + d).r, c.g, pic(uv - d).b, c.a);
    }
    case 9: // Glitch
    {
        float beat = floor(time * 14 * rate);
        float on = step(0.45, hash(float2(beat, 3.1))) * amount;
        float row = floor(uv.y * (8 + 26 * hash(float2(beat, 1.7))));
        float push = (hash(float2(row, beat)) - 0.5) * step(0.62, hash(float2(row, beat + 9))) * 0.22 * on;
        float2 block = floor(uv * float2(14, 9));
        float cell = step(0.93, hash(block + beat)) * on;
        float2 p = float2(uv.x + push + cell * (hash(block) - 0.5) * 0.2, uv.y);
        float split = 0.012 * on * (1 + 3 * abs(push) * 6);
        float4 g = float4(pic(p + float2(split, 0)).r, pic(p).g, pic(p - float2(split, 0)).b, c.a);
        g.rgb += (hash(uv * 700 + beat) - 0.5) * 0.05 * on;
        return g;
    }
    case 10: // Tape
    {
        float wobble = (noise(float2(uv.y * 24, time * 7 * rate)) - 0.5) * 0.006 * amount;
        float band = smoothstep(0.09, 0, abs(frac(uv.y * 0.8 + time * 0.11 * rate) - 0.5) - 0.02);
        float2 p = uv + float2(wobble + band * (noise(float2(uv.y * 90, time * 40)) - 0.5) * 0.05 * amount, 0);
        float3 y = pic(p).rgb, soft = smeared(p, float2(0.02 * amount, 0), 8).rgb;
        float3 t = soft + luma(y) - luma(soft);
        t = lerp(t, float3(pic(p + float2(0.006 * amount, 0)).r, t.g, pic(p - float2(0.006 * amount, 0)).b), 0.7);
        t = lerp(t, t * 0.9 + 0.05, amount) + (hash(uv * float2(640, 360) + frac(time) * 91) - 0.5) * (0.055 + band * 0.22) * amount;
        t *= 1 - 0.13 * amount * step(0.5, frac(uv.y * 240));
        return float4(t, c.a);
    }
    case 11: { float s = 0.5 + 0.5 * cos(uv.y / b.w * PI * 0.66); return float4(c.rgb * lerp(1, 0.55 + 0.6 * s, amount), c.a); }
    case 12:
    {
        float g = hash(floor(uv / b.zw / 1.5) + frac(time * rate) * 517.0) + hash(floor(uv / b.zw / 2.5) + frac(time * rate) * 91.0) - 1;
        return float4(c.rgb + g * 0.13 * amount * (1 - 0.6 * luma(c.rgb)), c.a);
    }
    case 13: { float d = length(from * float2(ratio, 1) / max(ratio, 1)); return float4(c.rgb * lerp(1, smoothstep(0.72, 0.2, d), amount), c.a); }
    case 14: { float bar = amount * 0.22; float d = min(uv.y, 1 - uv.y); return lerp(float4(color.rgb, 1), c, smoothstep(bar - b.w, bar + b.w, d)); }
    case 15: return blurred(uv, amount * amount * 0.09);
    case 16: return smeared(uv, -from * amount * 0.55, 24);
    case 17: // Glow: tex1 holds the soft picture
    {
        float3 soft = tex1.SampleLevel(smooth_edge, uv, 0).rgb;
        float3 light = max(0, soft - 0.42) * 2.1;
        return float4(1 - (1 - saturate(c.rgb)) * (1 - saturate(light * amount * 1.5)), c.a);
    }
    case 18:
    {
        float3 around = (pic(uv + float2(b.z, 0)).rgb + pic(uv - float2(b.z, 0)).rgb + pic(uv + float2(0, b.w)).rgb + pic(uv - float2(0, b.w)).rgb) / 4;
        return float4(saturate(c.rgb + (c.rgb - around) * amount * 4), c.a);
    }
    case 19: { float cells = lerp(260, 14, sqrt(amount)); float2 g = float2(cells * ratio, cells); return pic((floor(uv * g) + 0.5) / g); }
    case 20: { float n = lerp(16, 3, amount); float3 q = floor(saturate(c.rgb) * n + 0.5) / n; return float4(q, c.a); }
    case 21: // Bright parts turn first, because a mix with the opposite would only be gray.
    {
        float from_here = (1 - amount) * 1.1 - 0.05;
        return float4(lerp(c.rgb, c.a - c.rgb, smoothstep(from_here - 0.05, from_here + 0.05, c.rgb)), c.a);
    }
    case 22: return pic(float2(uv.x < 0.5 ? uv.x : 1 - uv.x, uv.y));
    case 23:
    {
        float2 p = from * float2(ratio, 1); float parts = 4 + floor(amount * 8);
        float angle = atan2(p.y, p.x) + time * 0.25, slice = 2 * PI / parts;
        angle = abs(frac(angle / slice) - 0.5) * slice;
        return pic(mirrored(middle + float2(cos(angle), sin(angle)) * length(p) / float2(ratio, 1)));
    }
    case 24: { float2 p = from * float2(ratio, 1); float bend = amount * 1.7, corner = (ratio * ratio + 1) / 4; return pic(mirrored(middle + from * (1 + bend * dot(p, p)) / (1 + bend * corner))); }
    case 25: return pic(mirrored(uv + float2(sin(uv.y * 14 + time * 5 * rate), cos(uv.x * 11 + time * 4 * rate)) * 0.018 * amount));
    case 26: // Neon edges
    {
        float2 d = b.zw * 1.3;
        float3 gx = pic(uv + float2(d.x, 0)).rgb - pic(uv - float2(d.x, 0)).rgb, gy = pic(uv + float2(0, d.y)).rgb - pic(uv - float2(0, d.y)).rgb;
        float e = saturate(sqrt(dot(gx, gx) + dot(gy, gy)) * 2.4);
        float3 hue = 0.5 + 0.5 * cos(2 * PI * (uv.x * 0.6 + uv.y * 0.4 + time * 0.15 + float3(0, 0.33, 0.67)));
        return float4(lerp(c.rgb, c.rgb * 0.16 + hue * e * 1.35, amount), c.a);
    }
    case 27:
    {
        float3 k = color.rgb; float2 kc = float2(k.b - luma(k), k.r - luma(k)), pc = float2(c.b - luma(c.rgb), c.r - luma(c.rgb));
        float same = saturate(dot(normalize(kc + 1e-4), normalize(pc + 1e-4))) * smoothstep(0.02, 0.12, length(pc));
        return float4(lerp(luma(c.rgb).xxx, c.rgb, smoothstep(0.55, 0.9, same)), c.a);
    }
    }
    return c;
}

float4 ps_effect(Pixel i) : SV_Target { return effect(i.uv, i.pos.xy); }

// Halves a picture; run a few times it makes a wide, cheap blur.
float4 ps_half(Pixel i) : SV_Target
{
    float2 d = b.zw;
    return (pic(i.uv + d * float2(-1, -1)) + pic(i.uv + d * float2(1, -1)) + pic(i.uv + d * float2(-1, 1)) + pic(i.uv + d * float2(1, 1)) + pic(i.uv) * 4) / 8;
}

// Changes a part of the picture below. `color` holds the place: middle, half size.
float4 ps_area(Pixel i) : SV_Target
{
    float ratio = b.w / b.z;
    float2 p = turn((i.uv - color.xy) * float2(ratio, 1), -look0.x), h = color.zw * float2(ratio, 1);
    float d = more.y > 0.5 ? (length(p / h) - 1) * min(h.x, h.y) : max(abs(p.x) - h.x, abs(p.y) - h.y);
    float in_it = saturate(0.5 - d / b.w / 1.5) * more.x;
    float4 c = pic(i.uv), n = c;
    int kind = (int)a.x;
    if (kind == 0) n = blurred(i.uv, 0.012 + a.y * 0.05);
    if (kind == 1) { float cells = lerp(110, 14, a.y); float2 g = float2(cells * ratio, cells); n = pic((floor(i.uv * g) + 0.5) / g); }
    if (kind == 2) { n = c; c.rgb *= 1 - a.y * 0.88 * more.x; in_it = saturate(0.5 - d / 0.03); }
    if (kind == 3) n = pic(color.xy + (i.uv - color.xy) / (1 + a.y * 2.5));
    float rim = kind == 3 ? saturate(1 - abs(d) / b.w / 2.5) * more.x : 0;
    return lerp(lerp(c, n, in_it), float4(1, 1, 1, 1), rim);
}

float4 over(float4 top, float4 under) { return top + under * (1 - top.a); }

// tex0 leaves, tex1 arrives.
float4 out_(float2 uv) { return all(uv >= 0) && all(uv <= 1) ? tex0.SampleLevel(smooth_edge, uv, 0) : 0; }
float4 in_(float2 uv) { return all(uv >= 0) && all(uv <= 1) ? tex1.SampleLevel(smooth_edge, uv, 0) : 0; }
float4 smear2(bool second, float2 uv, float2 way)
{
    float4 sum = 0; float shift = hash(uv * 551.9) - 0.5;
    [loop] for (int n = 0; n < 18; n++) { float2 at = mirrored(uv + way * ((n + 0.5 + shift) / 18 - 0.5)); sum += second ? in_(at) : out_(at); }
    return sum / 18;
}

float4 ps_transition(Pixel i) : SV_Target
{
    int kind = (int)a.x; float t = a.y; float2 uv = i.uv; float ratio = b.w / b.z;
    float e = t < 0.5 ? 4 * t * t * t : 1 - pow(abs(-2 * t + 2), 3) / 2, fast = sin(t * PI);
    float2 c = uv - 0.5;
    switch (kind)
    {
    case 1: return lerp(out_(uv), in_(uv), smoothstep(0, 1, t));
    case 2: return t < 0.5 ? lerp(out_(uv), float4(0, 0, 0, 1), smoothstep(0, 0.5, t)) : lerp(float4(0, 0, 0, 1), in_(uv), smoothstep(0.5, 1, t));
    case 3: return t < 0.5 ? lerp(out_(uv), 1, smoothstep(0, 0.45, t)) : lerp(1, in_(uv), smoothstep(0.5, 1, t));
    case 4: case 5: case 6: case 7: // slides over
    {
        float2 way = kind == 4 ? float2(1, 0) : kind == 5 ? float2(-1, 0) : kind == 6 ? float2(0, 1) : float2(0, -1);
        float2 at = uv - way * (1 - e); float4 n = in_(at);
        float shade = 1 - 0.55 * e;
        return over(n, out_(uv) * float4(shade, shade, shade, 1));
    }
    case 8: return uv.x < 1 - e ? out_(uv + float2(e, 0)) : in_(uv - float2(1 - e, 0));
    case 9: return uv.x > e ? out_(uv - float2(e, 0)) : in_(uv + float2(1 - e, 0));
    case 10: case 11: // whip
    {
        // Both pictures side by side, seen by a camera that turns too fast.
        float at = kind == 10 ? e : -e, streak = fast * 0.55, shift = hash(uv * 551.9) - 0.5;
        float4 sum = 0;
        [loop] for (int n = 0; n < 24; n++)
        {
            float x = uv.x + at + streak * ((n + 0.5 + shift) / 24 - 0.5);
            bool second = kind == 10 ? x > 1 : x < 0;
            float2 p = float2(frac(x), uv.y);
            sum += second ? in_(p) : out_(p);
        }
        return sum / 24;
    }
    case 12: { float z = 1 + e * 2.6, y = 1 / (1 + (1 - e) * 0.9); return lerp(smear2(false, 0.5 + c / z, -c * fast * 0.5), smear2(true, 0.5 + c / (y * 1.0) * y * y, -c * fast * 0.5), smoothstep(0.35, 0.65, t)); }
    case 13: { float z = 1 / (1 + e * 1.4), y = 1 + (1 - e) * 1.6; return lerp(smear2(false, mirrored(0.5 + c / z), c * fast * 0.5), smear2(true, 0.5 + c / y, c * fast * 0.5), smoothstep(0.35, 0.65, t)); }
    case 14:
    {
        float angle = t < 0.5 ? e * 2.4 : (e - 1) * 2.4; float4 sum = 0;
        [loop] for (int n = 0; n < 14; n++)
        {
            float2 p = turn(c * float2(ratio, 1), angle + (n / 14.0 - 0.5) * fast * 0.5) / float2(ratio, 1) / (1 + fast * 0.35) + 0.5;
            sum += t < 0.5 ? out_(mirrored(p)) : in_(mirrored(p));
        }
        return sum / 14;
    }
    case 15:
    {
        float4 sum = 0; float r = fast * 0.055, start = hash(uv * 317.1) * 6.28;
        [loop] for (int n = 0; n < 24; n++) { float2 p = uv + turn(float2(sqrt((n + 0.5) / 24), 0), start + n * 2.4) * r / float2(ratio, 1); sum += lerp(out_(saturate(p)), in_(saturate(p)), smoothstep(0.3, 0.7, t)); }
        return sum / 24;
    }
    case 16:
    {
        float beat = floor(t * 9), row = floor(uv.y * 22);
        float push = (hash(float2(row, beat)) - 0.5) * 0.3 * fast * step(0.4, hash(float2(row, beat + 5)));
        bool second = hash(float2(floor(uv.y * 11), beat + 2)) < smoothstep(0.15, 0.85, t);
        float s = 0.02 * fast; float2 p = float2(uv.x + push, uv.y);
        float4 r = second ? in_(mirrored(p + float2(s, 0))) : out_(mirrored(p + float2(s, 0))), g = second ? in_(mirrored(p)) : out_(mirrored(p)), q = second ? in_(mirrored(p - float2(s, 0))) : out_(mirrored(p - float2(s, 0)));
        return float4(r.r, g.g, q.b, g.a);
    }
    case 17: { float d = length(c * float2(ratio, 1)), r = e * 0.5 * sqrt(ratio * ratio + 1) * 1.03; return lerp(in_(uv), out_(uv), smoothstep(r - 0.012, r, d)); }
    case 18: { float d = abs(c.x) * ratio + abs(c.y), r = e * (ratio + 1) * 0.52; return lerp(in_(uv), out_(uv), smoothstep(r - 0.008, r, d)); }
    case 19: { float s = frac(uv.x * 9), on = saturate(e * 1.7 - uv.x * 0.7); return s < on ? in_(uv) : out_(uv); }
    case 20: { float n = lerp(150, 12, fast); float2 g = float2(n * ratio, n), p = fast > 0.02 ? (floor(uv * g) + 0.5) / g : uv; return t < 0.5 ? out_(p) : in_(p); }
    case 21: // light burn
    {
        float f = noise(uv * float2(3, 2) + 3) * 0.6 + noise(uv * float2(9, 7)) * 0.3 + uv.x * 0.35;
        float edge = f / 1.25 - (t * 1.5 - 0.25), hot = exp(-abs(edge) * 14) * fast;
        float4 m = lerp(in_(uv), out_(uv), smoothstep(-0.06, 0.06, edge));
        return float4(1 - (1 - m.rgb) * (1 - saturate(float3(1.6, 0.75, 0.22) * hot)), m.a);
    }
    }
    return t < 0.5 ? out_(uv) : in_(uv);
}

// Puts a finished layer (tex0) on the picture so far (tex1).
float4 ps_blend(Pixel i) : SV_Target
{
    float4 s = tex0.SampleLevel(smooth_edge, i.uv, 0) * more.x, d = tex1.SampleLevel(smooth_edge, i.uv, 0);
    if (s.a <= 0) return d;
    float3 t = s.rgb / s.a, u = d.a > 0 ? d.rgb / d.a : 0, r = t;
    int kind = (int)a.x;
    if (kind == 1) r = t + u;
    if (kind == 2) r = 1 - (1 - t) * (1 - u);
    if (kind == 3) r = t * u;
    if (kind == 4) r = u < 0.5 ? 2 * t * u : 1 - 2 * (1 - t) * (1 - u);
    if (kind == 5) r = max(t, u);
    if (kind == 6) r = min(t, u);
    if (kind == 7) r = abs(t - u);
    r = lerp(t, saturate(r), d.a);
    return float4(r * s.a + d.rgb * (1 - s.a), s.a + d.a * (1 - s.a));
}

// The finished picture, on its background, with a little noise against banding.
float4 ps_final(Pixel i) : SV_Target
{
    float4 c = pic(i.uv);
    float3 n = c.rgb + color.rgb * (1 - c.a) + (hash(i.pos.xy) - 0.5) / 255;
    return float4(saturate(n), 1);
}

float4 ps_copy(Pixel i) : SV_Target { return pic(i.uv) * more.x; }
