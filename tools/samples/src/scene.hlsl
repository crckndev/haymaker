// A small made-up shooter: a street of boxes seen from behind a rifle.

cbuffer Scene : register(b0)
{
    float time;
    float seed;
    float2 size;
    float3 sky_high;
    float indoor;
    float3 sky_low;
    float wild;
    float3 wall_a;
    float flash;     // muzzle flash, 1 at the shot
    float3 wall_b;
    float aim;       // how corner the view has turned towards the enemy
    float3 floor_color;
    float fall;      // 0 standing, 1 on the ground, above 1 gone
    float3 sun_color;
    float sun_height;
    float3 enemy;    // position on the ground
    float weapon;    // 0 rifle, 1 knife
    float4 feed;     // age of the last kills in seconds, negative when there is none
};

float4 vs(uint id : SV_VertexID) : SV_Position
{
    float2 t = float2((id << 1) & 2, id & 2);
    return float4(t * float2(2, -2) + float2(-1, 1), 0, 1);
}

float hash(float2 p)
{
    p = frac(p * float2(123.34, 456.21) + seed * 0.137);
    p += dot(p, p + 45.32);
    return frac(p.x * p.y);
}

float noise(float2 p)
{
    float2 i = floor(p), f = frac(p);
    f = f * f * (3 - 2 * f);
    float a = hash(i), b = hash(i + float2(1, 0)), c = hash(i + float2(0, 1)), d = hash(i + 1);
    return lerp(lerp(a, b, f.x), lerp(c, d, f.x), f.y);
}

float box(float3 p, float3 half_size)
{
    float3 d = abs(p) - half_size;
    return length(max(d, 0)) + min(max(d.x, max(d.y, d.z)), 0);
}

float capsule(float3 p, float3 a, float3 b, float r)
{
    float3 pa = p - a, ba = b - a;
    return length(pa - ba * saturate(dot(pa, ba) / dot(ba, ba))) - r;
}

float hills(float2 p)
{
    return wild * (0.9 * sin(p.x * 0.13 + seed) * sin(p.y * 0.09) + 0.35 * sin(p.x * 0.31 + p.y * 0.22));
}

static const float CELL = 9.0;

float building(float3 p, float cell, float side)
{
    float h = lerp(3.6, 9.5, hash(float2(cell, side * 3.1 + 7)));
    float back = 1.6 * hash(float2(cell, side + 9));
    if (wild > 0.5 && hash(float2(cell, side + 4)) > 0.45)
        return 4.0; // open land between the towers
    float3 c = float3(side * p.x - 9.6 - back - wild * 3, p.y - h * 0.5, p.z - (cell + 0.5) * CELL);
    float body = box(c, float3(4.2, h * 0.5, 4.15));
    float ledge = box(c - float3(0, h * 0.5, 0), float3(4.4, 0.12, 4.35));
    return min(body, ledge);
}

// Distance and material.
float2 world(float3 p)
{
    float2 best = float2(p.y - hills(p.xz), 0);
    if (indoor > 0.5)
    {
        // A corridor with side rooms.
        float cell = floor(p.z / 6.0);
        float z = p.z - (cell + 0.5) * 6.0;
        float opening = box(float3(abs(p.x) - 3.2, p.y - 1.15, z), float3(0.9, 1.15, 0.75));
        float walls = max(3.0 - abs(p.x), -opening);
        float back = 8.5 - abs(p.x);
        float rooms = min(max(walls, abs(p.x) - 3.35), back);
        best = rooms < best.x ? float2(rooms, 1) : best;
        float top = 3.1 - p.y;
        best = top < best.x ? float2(top, 2) : best;
        float beam = box(float3(p.x, p.y - 3.05, z - 3.0), float3(9, 0.16, 0.12));
        best = beam < best.x ? float2(beam, 3) : best;
    }
    else
    {
        float side = p.x < 0 ? -1 : 1;
        float cell = floor(p.z / CELL);
        float next = cell + (frac(p.z / CELL) > 0.5 ? 1 : -1);
        float a = building(p, cell, side), b = building(p, next, side);
        float walls = min(a, b);
        float material = hash(float2(a < b ? cell : next, side)) > 0.5 ? 1 : 2;
        best = walls < best.x ? float2(walls, material) : best;
        if (wild < 0.5 && hash(float2(cell, 77)) > 0.72)
        {
            float bridge = box(p - float3(0, 5.0, (cell + 0.5) * CELL), float3(6.5, 0.55, 1.3));
            best = bridge < best.x ? float2(bridge, 1) : best;
        }
    }
    float spacing = indoor > 0.5 ? 8.0 : 6.5;
    float spot = floor(p.z / spacing);
    float x = lerp(1.7, indoor > 0.5 ? 2.3 : 4.2, hash(float2(spot, 21))) * (hash(float2(spot, 5)) > 0.5 ? 1 : -1);
    float s = lerp(0.45, 0.85, hash(float2(spot, 33)));
    float3 c = p - float3(x, s + hills(float2(x, p.z)), (spot + 0.5) * spacing);
    float crate = box(c, s) - 0.02;
    if (hash(float2(spot, 41)) > 0.55)
        crate = min(crate, box(c - float3(0.12, s * 1.62, 0.06), s * 0.62) - 0.02);
    best = crate < best.x ? float2(crate, 3) : best;

    if (fall < 1.6)
    {
        float3 e = p - enemy - float3(0, hills(enemy.xz), 0);
        float lean = saturate(fall) * 1.45;
        e.yz = float2(e.y * cos(lean) - e.z * sin(lean), e.y * sin(lean) + e.z * cos(lean));
        float body = capsule(e, float3(0, 0.95, 0), float3(0, 1.38, 0), 0.2);
        body = min(body, capsule(e, float3(-0.12, 0.05, 0), float3(-0.09, 0.85, 0), 0.095));
        body = min(body, capsule(e, float3(0.14, 0.05, 0.1), float3(0.09, 0.85, 0), 0.095));
        body = min(body, capsule(e, float3(-0.26, 1.35, 0), float3(0.05, 1.12, -0.34), 0.065));
        body = min(body, length(e - float3(0, 1.72, 0)) - 0.14);
        best = body < best.x ? float2(body, 4) : best;
    }
    return best;
}

float3 normal_at(float3 p)
{
    const float2 k = float2(1, -1);
    const float h = 0.002;
    return normalize(k.xyy * world(p + k.xyy * h).x + k.yyx * world(p + k.yyx * h).x +
                     k.yxy * world(p + k.yxy * h).x + k.xxx * world(p + k.xxx * h).x);
}

float shadow(float3 p, float3 dir)
{
    float lit = 1, t = 0.06;
    [loop] for (int i = 0; i < 22 && t < 22; i++)
    {
        float d = world(p + dir * t).x;
        lit = min(lit, 9 * d / t);
        if (lit < 0.01)
            break;
        t += clamp(d, 0.08, 1.4);
    }
    return saturate(lit);
}

float3 surface(float3 p, float3 n, float material)
{
    float2 wall = abs(n.x) > abs(n.z) ? p.zy : p.xy;
    float grain = noise(p.xz * 5 + p.y * 7) * 0.5 + noise(wall * 1.3) * 0.5;
    if (material < 0.5)
    {
        float2 tile = abs(frac(p.xz / 1.4) - 0.5);
        float seam = wild > 0.5 ? 1 : smoothstep(0.5, 0.47, max(tile.x, tile.y)) * 0.18 + 0.82;
        return floor_color * seam * lerp(0.78, 1.12, grain);
    }
    if (material < 2.5)
    {
        float3 color = (material < 1.5 ? wall_a : wall_b) * lerp(0.84, 1.08, grain);
        color *= lerp(0.72, 1, saturate(p.y * 0.9)); // dirt near the ground
        if (indoor > 0.5)
            return material > 1.5 ? color * 0.9 : color * (p.y < 1.0 ? 0.62 : 1);
        if (abs(n.y) < 0.5)
        {
            float2 grid = float2(frac(wall.x / 2.25) - 0.5, frac((wall.y - 0.5) / 2.7) - 0.5);
            bool has = hash(floor(float2(wall.x / 2.25, (wall.y - 0.5) / 2.7)) + 3) > 0.42 && wall.y > 0.6;
            float frame = max(abs(grid.x) - 0.24, abs(grid.y + 0.04) - 0.26);
            if (has && frame < 0.045)
                color = frame < 0 ? float3(0.06, 0.075, 0.09) + 0.05 * grid.y : color * 1.22;
        }
        return color;
    }
    if (material < 3.5)
    {
        float plank = abs(frac(wall.y * 3.2) - 0.5);
        return float3(0.42, 0.29, 0.17) * lerp(0.7, 1.1, grain) * (0.75 + 0.25 * smoothstep(0.5, 0.42, plank));
    }
    return p.y - hills(p.xz) > 1.55 ? float3(0.62, 0.44, 0.33) : lerp(float3(0.55, 0.2, 0.12), float3(0.16, 0.16, 0.18), step(p.y, 0.9));
}

float slab(float2 p, float2 center, float2 half_size, float angle)
{
    p -= center;
    p = float2(p.x * cos(angle) + p.y * sin(angle), -p.x * sin(angle) + p.y * cos(angle));
    float2 d = abs(p) - half_size;
    return length(max(d, 0)) + min(max(d.x, d.y), 0) - 0.006;
}

float3 over(float3 under, float3 color, float distance, float alpha)
{
    return lerp(under, color, alpha * saturate(0.5 - distance * size.y));
}

// A flat rectangle of the on-screen display, placed in 1080p units.
float3 panel(float3 under, float2 pixel, float left, float top, float w, float h, float3 color, float alpha)
{
    float2 center = float2(left + w * 0.5, top + h * 0.5) / 1080;
    float2 half_size = float2(w, h) * 0.5 / 1080 - 0.004;
    return over(under, color, slab(pixel / size.y, center, half_size, 0), alpha);
}

float4 ps(float4 pos : SV_Position) : SV_Target
{
    float2 uv = (pos.xy - 0.5 * size) / size.y;
    float3 eye = float3(1.0 * sin(time * 0.35 + seed), 0, time * 3.1 + seed * 37);
    eye.x *= indoor > 0.5 ? 0.8 : 1.4;
    eye.y = 1.66 + 0.035 * sin(time * 9.5) + hills(eye.xz);
    float3 forward = normalize(float3(0.32 * sin(time * 0.6 + seed * 2), -0.03 + 0.03 * sin(time * 0.8), 1));
    float3 target = normalize(enemy + float3(0, 1.45 + hills(enemy.xz), 0) - eye);
    forward = normalize(lerp(forward, target, aim));
    forward.y += flash * 0.012;
    float3 right = normalize(cross(float3(0, 1, 0), forward));
    float3 up = cross(forward, right);
    float3 dir = normalize(forward + right * uv.x * 1.3 - up * uv.y * 1.3);

    float t = 0.05, material = -1;
    [loop] for (int i = 0; i < 110; i++)
    {
        float2 hit = world(eye + dir * t);
        if (hit.x < 0.0012 * t)
        {
            material = hit.y;
            break;
        }
        t += hit.x * 0.86;
        if (t > 90)
            break;
    }
    float3 sun = normalize(float3(-0.55, sun_height, -0.32));
    float3 sky = lerp(sky_low, sky_high, saturate(dir.y * 2.2 + 0.05));
    sky += sun_color * 0.25 * pow(saturate(dot(dir, sun)), 40);
    float cloud = noise(dir.xz / max(dir.y, 0.05) * 1.6 + time * 0.02);
    sky = lerp(sky, 1, saturate(cloud - 0.55) * 0.9 * saturate(dir.y * 5));
    float3 color = sky;
    if (material >= 0)
    {
        float3 p = eye + dir * t, n = normal_at(p);
        float3 base = surface(p, n, material);
        float open = saturate(world(p + n * 0.35).x / 0.35) * 0.55 + saturate(world(p + n * 0.9).x / 0.9) * 0.45;
        float3 light;
        if (indoor > 0.5)
        {
            float lamp = frac(eye.z * 0 + p.z / 6.0) - 0.5;
            float glow = exp(-lamp * lamp * 9) * saturate(1.25 - abs(p.x) * 0.16);
            light = sky_low * 0.62 + sun_color * 1.5 * glow * saturate(0.35 + 0.65 * saturate(n.y + 0.55));
        }
        else
        {
            float direct = saturate(dot(n, sun));
            direct *= direct > 0 ? shadow(p + n * 0.02, sun) : 0;
            light = sun_color * direct * 1.55 + sky_high * 0.42 * (0.6 + 0.4 * n.y) + sky_low * 0.14;
        }
        light *= lerp(0.35, 1, open);
        light += float3(1, 0.62, 0.25) * flash * 1.6 / (1 + t * t * 0.22);
        color = base * light;
        color = lerp(color, indoor > 0.5 ? sky_low * 0.25 : sky_low, 1 - exp(-t * (indoor > 0.5 ? 0.03 : 0.014)));
    }
    color = color / (1 + color * 0.28) * 1.18;
    color = pow(saturate(color), 1 / 1.35);

    // What the player holds, drawn flat over the picture.
    float2 g = (pos.xy - float2(size.x * 0.755, size.y * 1.0)) / size.y;
    g += float2(-0.018, -0.022) * flash + float2(0.006 * sin(time * 4.7), 0.007 * abs(sin(time * 4.7)));
    float3 metal = float3(0.085, 0.09, 0.1), glove = float3(0.13, 0.12, 0.11);
    if (weapon < 0.5)
    {
        const float a = 0.42;
        float gun = slab(g, float2(-0.25, -0.235), float2(0.15, 0.007), a);
        gun = min(gun, slab(g, float2(-0.155, -0.19), float2(0.095, 0.026), a));
        gun = min(gun, slab(g, float2(-0.01, -0.115), float2(0.11, 0.036), a));
        gun = min(gun, slab(g, float2(-0.05, -0.035), float2(0.026, 0.075), a - 0.28));
        gun = min(gun, slab(g, float2(-0.035, -0.178), float2(0.036, 0.011), a));
        float shade = saturate(0.55 - (g.y + 0.115 - (g.x + 0.01) * 0.44) * 9);
        color = over(color, metal * (0.8 + shade * 1.5), gun, 1);
        float hand = slab(g, float2(-0.165, -0.135), float2(0.045, 0.028), a);
        hand = min(hand, slab(g, float2(-0.06, 0.01), float2(0.12, 0.05), 1.0));
        color = over(color, glove * (1 + shade * 0.8), hand, 1);
        float2 tip = g - float2(-0.39, -0.30);
        float star = exp(-length(tip) * 16) + 0.5 * exp(-abs(tip.x * tip.y) * 900 - length(tip) * 9);
        color += float3(1, 0.72, 0.35) * star * flash * 1.7;
    }
    else
    {
        float blade = slab(g, float2(-0.17, -0.27), float2(0.12, 0.017), 0.95 - flash * 0.8);
        color = over(color, float3(0.62, 0.65, 0.68), blade, 1);
        color = over(color, glove, slab(g, float2(-0.06, -0.1), float2(0.075, 0.045), 0.95), 1);
    }

    float2 px = abs(pos.xy - 0.5 * size) * 1080 / size.y;
    if (min(px.x, px.y) < 1 && max(px.x, px.y) > 4 && max(px.x, px.y) < 13)
        color = float3(0.55, 1, 0.6);
    float2 hud = pos.xy * 1080 / size.y;
    float2 corner = size * 1080 / size.y;
    color = panel(color, pos.xy, 40, corner.y - 74, 210, 34, 0, 0.42);
    color = panel(color, pos.xy, 52, corner.y - 62, 150, 10, float3(0.92, 0.93, 0.9), 0.85);
    color = panel(color, pos.xy, corner.x - 210, corner.y - 74, 170, 34, 0, 0.42);
    color = panel(color, pos.xy, corner.x * 0.5 - 150, 18, 300, 40, 0, 0.4);
    color = panel(color, pos.xy, corner.x * 0.5 - 134, 30, 90, 16, float3(0.42, 0.62, 0.88), 0.85);
    color = panel(color, pos.xy, corner.x * 0.5 + 44, 30, 90, 16, float3(0.9, 0.66, 0.3), 0.85);
    int row = 0;
    [unroll] for (int k = 0; k < 4; k++)
        if (feed[k] >= 0 && feed[k] < 5)
        {
            float a = saturate(feed[k] * 8) * saturate((5 - feed[k]) * 2);
            float y = 84 + row * 40;
            color = panel(color, pos.xy, corner.x - 330, y, 290, 32, float3(0.05, 0.05, 0.06), 0.62 * a);
            color = panel(color, pos.xy, corner.x - 318, y + 10, 92, 12, float3(0.42, 0.62, 0.88), 0.9 * a);
            color = panel(color, pos.xy, corner.x - 208, y + 11, 52, 10, float3(0.85, 0.86, 0.88), 0.9 * a);
            color = panel(color, pos.xy, corner.x - 138, y + 10, 84, 12, float3(0.9, 0.66, 0.3), 0.9 * a);
            row++;
        }
    float vignette = 1 - 0.22 * dot(uv, uv) * 1.6;
    return float4(color * vignette, 1);
}
