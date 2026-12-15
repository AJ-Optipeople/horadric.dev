// The rune stone of horadric.dev, live, as the Hireling's cube. Ported
// from the website's stone-shader.ts (itself the app's icon source,
// assets/icon/stone.html, made live), with the same stone: its box, its
// roughness, chips and seed, its raking key light and cold rim, its runes
// cut in. Changed for a cube some 70 to 140 pixels across that turns all
// day over other windows:
//
// - Seen straight on, without perspective, turned by the cube's own
//   motion (horadric_core::cube): its outline is the flat cube's, so the
//   window's hand takes clicks on exactly the stone.
// - Every octave of noise finer than about two texels is left out, its
//   mean put in its place, and the normal is taken a texel wide, so
//   nothing shimmers as it turns.
// - The runes burn only in their cuts, each stroke as bright as the
//   cube's ink says, in the state's colour. Nothing glows in the air
//   round the stone: the fog is the one soft thing.
// - No fire and no lens: the website's play, not the Hireling's.
//
// Its edges come out antialiased with premultiplied alpha: a ray that
// passes within half a texel of the stone covers that part of its texel,
// and below 175 percent the picture is drawn at twice the screen's
// pixels and halved.

cbuffer Stone : register(b0)
{
    // The view, row by row: a point p of the stone is at eye x, y, z
    // dot(R0, p), dot(R1, p), dot(R2, p). Eye z points at the viewer.
    float4 R0;
    float4 R1;
    float4 R2;
    // rgb: the state's colour, linear.
    float4 Light;
    // x: the stone's units a texel; y: texels across; z: time, seconds;
    // w: how much more light the stone takes than the website's.
    float4 View;
    // x: fog at the foot, 0 to 1; y: the backdrop's brightness, 0 to 1;
    // z: fog time; w: the rune cut's half width.
    float4 Look;
    // The brightness of stroke i of glyph g at g * 5 + i, 0 to 1.
    float4 Strokes[8];
};

static const float ROUGH = 100.0 / 60.0;
static const float CHIPS = 40.0 / 55.0;
static const float SEED = 11.0 * 3.7;
// horadric_core::cube::FOG_RGB, the fog sprites' colour.
static const float3 FOG = float3(70.0, 74.0, 84.0) / 255.0;

// The six runes, five strokes each (from.xy, to.zw); a rune of four
// repeats its last. The website's table, which the flat cube's GLYPHS is.
static const float4 SEG[30] = {
    float4(0, -1, 0, 1), float4(0, .2, -.62, .82), float4(0, .2, .62, .82), float4(-.42, -.5, .42, -.5), float4(-.42, -.5, .42, -.5),
    float4(-.6, .9, .6, -.9), float4(.6, .9, -.6, -.9), float4(-.6, .9, .6, .9), float4(-.6, -.9, .6, -.9), float4(-.6, -.9, .6, -.9),
    float4(-.7, 1, -.7, -1), float4(-.7, .45, .7, 1), float4(-.7, -.15, .7, .4), float4(.7, -1, .05, -.45), float4(.7, -1, .05, -.45),
    float4(0, 1, .62, 0), float4(.62, 0, 0, -1), float4(0, -1, -.62, 0), float4(-.62, 0, 0, 1), float4(0, 1, 0, -1),
    float4(-.8, -.7, 0, .9), float4(0, .9, .8, -.7), float4(.8, -.7, -.8, -.7), float4(0, .9, 0, -.2), float4(0, .9, 0, -.2),
    float4(-.7, .85, .7, .3), float4(.7, .3, -.7, -.25), float4(-.7, -.25, .7, -.8), float4(0, 1, 0, -1), float4(0, 1, 0, -1)
};

float h31(float3 p)
{
    p = frac(p * .3183099 + .1);
    p *= 17.0;
    return frac(p.x * p.y * p.z * (p.x + p.y + p.z));
}

float vnoise(float3 x)
{
    float3 i = floor(x), f = frac(x);
    f = f * f * (3.0 - 2.0 * f);
    return lerp(lerp(lerp(h31(i), h31(i + float3(1, 0, 0)), f.x), lerp(h31(i + float3(0, 1, 0)), h31(i + float3(1, 1, 0)), f.x), f.y),
                lerp(lerp(h31(i + float3(0, 0, 1)), h31(i + float3(1, 0, 1)), f.x), lerp(h31(i + float3(0, 1, 1)), h31(i + float3(1, 1, 1)), f.x), f.y), f.z);
}

// How much of an octave of `freq` to keep: none when its grain is under
// about two texels, where it could only shimmer.
float lod(float freq)
{
    return smoothstep(2.0, 4.0, 1.0 / (freq * View.x));
}

// The website's fbm and ridged, each octave too fine for the texel left
// out for its mean. `freq` is the first octave's.
float fbm(float3 p, float freq)
{
    float a = .5, s = 0.0;
    [loop] for (int i = 0; i < 5; i++)
    {
        float w = lod(freq);
        [branch] if (w > 0.0)
            s += a * lerp(.5, vnoise(p), w);
        else
            s += a * .5;
        p = p * 2.03 + float3(1.7, 9.2, 3.1);
        a *= .5;
        freq *= 2.03;
    }
    return s;
}

float ridged(float3 p, float freq)
{
    float a = .5, s = 0.0;
    [loop] for (int i = 0; i < 4; i++)
    {
        float w = lod(freq);
        [branch] if (w > 0.0)
        {
            float n = 1.0 - abs(vnoise(p) * 2.0 - 1.0);
            s += a * lerp(.37, n * n, w);
        }
        else
            s += a * .37;
        p = p * 2.1 + 3.3;
        a *= .5;
        freq *= 2.1;
    }
    return s;
}

float seg(float2 p, float2 a, float2 b)
{
    float2 pa = p - a, ba = b - a;
    float h = saturate(dot(pa, ba) / dot(ba, ba));
    return length(pa - ba * h);
}

// The face a point is nearest: 0 +x, 1 -x, 2 +y, 3 -y, 4 +z, 5 -z.
int faceOf(float3 p)
{
    float3 a = abs(p);
    if (a.y >= a.x && a.y >= a.z) return p.y > 0.0 ? 2 : 3;
    if (a.x >= a.z) return p.x > 0.0 ? 0 : 1;
    return p.z > 0.0 ? 4 : 5;
}

// Distance, in the plane of the nearest face, to that face's rune, and
// which stroke is nearest, as g * 5 + i.
float2 runeD(float3 p)
{
    int f = faceOf(p);
    float2 uv;
    if (f == 2 || f == 3) uv = float2(p.x, -p.z * sign(p.y));
    else if (f == 0 || f == 1) uv = float2(p.z * sign(p.x), p.y);
    else uv = float2(-p.x * sign(p.z), p.y);
    int g = f == 0 ? 0 : f == 2 ? 1 : f == 5 ? 2 : f == 1 ? 3 : f == 4 ? 4 : 5;
    const float s = .46;
    uv /= s;
    float d = 1e3, at = 0.0;
    [unroll] for (int i = 0; i < 5; i++)
    {
        float4 k = SEG[g * 5 + i];
        float di = seg(uv, k.xy, k.zw);
        if (di < d) { d = di; at = float(g * 5 + i); }
    }
    return float2(d * s, at);
}

float stroke(float at)
{
    uint k = (uint)at;
    float4 s = Strokes[k >> 2];
    uint c = k & 3;
    return c == 0 ? s.x : c == 1 ? s.y : c == 2 ? s.z : s.w;
}

// The stone's distance and the rune's at p.
float2 map(float3 p)
{
    float3 q = abs(p) - .8;
    float box = length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0) - .14;
    // Far from the stone its roughness cannot matter: the plain box will do.
    if (box > .3) return float2(box, 1.0);
    float3 a = abs(p);
    float mx = max(a.x, max(a.y, a.z)), mn = min(a.x, min(a.y, a.z)), md = a.x + a.y + a.z - mx - mn;
    float edge = smoothstep(.55, .92, md);
    float3 s = p + SEED;
    float d = box;
    d += (fbm(s * 1.4, 1.4) - .5) * .08 * ROUGH;
    d += (ridged(s * 3.6, 3.6) - .35) * .028 * ROUGH;
    float fine = lod(14.0);
    [branch] if (fine > 0.0) d += (vnoise(s * 14.0) - .5) * .006 * ROUGH * fine;
    [branch] if (edge > 0.0) d += edge * max(0.0, fbm(s * 2.6 + 11.0, 2.6) - .45) * .45 * CHIPS;
    float r = runeD(p).x;
    float W = Look.w;
    d += (1.0 - smoothstep(W * .5, W, r)) * .085;
    return float2(d, r);
}

float3 aces(float3 x)
{
    return saturate((x * (2.51 * x + .03)) / (x * (2.43 * x + .59) + .14));
}

float4 vs(uint id : SV_VertexID) : SV_Position
{
    // One triangle over the whole target.
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 ps(float4 pos : SV_Position) : SV_Target
{
    float u = View.x;
    float mid = View.y * .5;
    float2 e = float2(pos.x - mid, mid - pos.y) * u;
    float3 r0 = R0.xyz, r1 = R1.xyz, r2 = R2.xyz;
    float3 ro = e.x * r0 + e.y * r1 + 3.0 * r2;
    float3 rd = -r2;
    // Fixed to the viewer, as the website's: up and left and a little in
    // front, and a cold rim from behind on the right.
    float3 key = normalize(-.55 * r0 + .85 * r1 + .35 * r2);
    float3 rim = normalize(.75 * r0 + .35 * r1 - .7 * r2);

    // Only through the box that holds the stone, and from where it enters.
    float3 bi = 1.0 / rd;
    float3 b1 = (-1.1 - ro) * bi, b2 = (1.1 - ro) * bi;
    float3 blo = min(b1, b2), bhi = max(b1, b2);
    float t = max(max(blo.x, blo.y), blo.z), tEnd = min(min(bhi.x, bhi.y), bhi.z);
    if (!(t < tEnd)) return 0;

    // One loop does it all, a phase at a time, as the website's: the march
    // (0), then at the hit its normal (1), occlusion (2) and shadow (3), so
    // map() is called from one place and compiled once.
    float eps = .04 * u;
    float nStep = max(.0024, .7 * u);
    bool hit = false;
    int phase = 0, k = 0;
    float3 p = 0, n = 0, ev = 0;
    float dMin = 1e3, tMin = t, cover = 1.0;
    float ao = 0.0, aw = 1.0, ah = 0.0, sh = 1.0, st = .02;
    [loop] for (int i = 0; i < 240; i++)
    {
        float3 q;
        if (phase == 0) q = ro + rd * t;
        else if (phase == 1)
        {
            ev = .5773 * (2.0 * float3(((k + 3) >> 1) & 1, (k >> 1) & 1, k & 1) - 1.0);
            q = p + ev * nStep;
        }
        else if (phase == 2) { ah = .025 * k; q = p + n * ah; }
        else q = p + n * .004 + key * st;
        float2 m = map(q);
        float d = m.x;
        if (phase == 0)
        {
            if (d < dMin) { dMin = d; tMin = t; }
            if (d < eps) { hit = true; p = q; phase = 1; k = 0; }
            else
            {
                // The rune cuts are steep: step carefully near them.
                t += d * (m.y < .1 ? .25 : .6);
                if (t > tEnd || i >= 160)
                {
                    // Passed within half a texel: the stone covers that
                    // part of it, shaded where it came closest.
                    cover = saturate(.5 - dMin / u);
                    if (cover <= 0.0) break;
                    hit = true; p = ro + rd * tMin; phase = 1; k = 0;
                }
            }
        }
        else if (phase == 1)
        {
            n += ev * d;
            if (++k == 4) { n = normalize(n); phase = 2; k = 1; }
        }
        else if (phase == 2)
        {
            ao += aw * (ah - d);
            aw *= .6;
            if (++k > 5) { ao = saturate(1.0 - 6.5 * ao); phase = 3; k = 0; }
        }
        else
        {
            sh = min(sh, 7.0 * d / st);
            st += clamp(d, .01, .15);
            if (sh < .002 || st > 4.0 || ++k >= 16) break;
        }
    }
    if (!hit) return 0;
    if (phase < 3) { n = normalize(n + 1e-6); ao = 1.0; }
    sh = saturate(sh);

    float2 rr = runeD(p);
    float r = rr.x;
    float b = stroke(rr.y);
    float W = Look.w;
    float inCut = 1.0 - smoothstep(W * .45, W, r);
    float tone = fbm((p + SEED) * 7.0, 7.0);
    // Basalt, near black, with a faint mineral fleck.
    float3 alb = float3(.011, .011, .013) * (.55 + .9 * tone) * View.w;
    float fl = lod(60.0);
    float fleck = 0.0;
    [branch] if (fl > 0.0) fleck = smoothstep(.74, .92, vnoise((p + SEED) * 60.0)) * fl;
    // A stone in a dark room: a low raking key so every crag throws its
    // shadow, a cold thin rim at the grazing edges to part it from the
    // dark behind (stronger the darker that is), little from below.
    float nk = dot(n, key);
    float dif = lerp(max(nk, 0.0), max((nk + .25) / 1.25, 0.0), .3);
    float graze = pow(1.0 - max(dot(n, -rd), 0.0), 3.0);
    float rimL = graze * max(dot(n, rim), 0.0) * (1.0 + .6 * (1.0 - Look.y));
    float sky = .5 + .5 * dot(n, r1);
    float3 hv = normalize(key - rd);
    float rough = lerp(.3, .85, tone);
    float spec = pow(max(dot(n, hv), 0.0), lerp(70.0, 14.0, rough)) * lerp(.1, .025, rough);
    float3 col = alb * (float3(1.0, .93, .84) * 1.8 * dif * sh
                      + float3(.5, .6, .88) * 2.6 * rimL * ao
                      + float3(.45, .5, .62) * .1 * sky * ao * ao);
    col += float3(1.0, .95, .88) * spec * (1.0 + fleck * 5.0) * sh * (1.0 - inCut);

    // The runes: lit only in their cuts, by the stroke's own brightness,
    // hot along the middle, the walls catching the floor's light, the heat
    // crawling slowly along. Unlit, a cut is only a dark groove.
    float3 L = Light.rgb;
    float flick = .65 + .7 * vnoise(p * 9.0 + SEED + float3(0.0, View.z * .7, View.z * .3));
    float core = 1.0 - smoothstep(0.0, W * .65, r);
    float burn = .02 + .98 * b;
    col += L * alb * ao * 24.0 * exp(-r * 20.0) * b;
    col += L * (inCut * 1.4 + core * core * 4.5) * flick * burn;
    col = lerp(col, float3(1.0, .93, .8) * L * 2.2, core * core * core * .2 * b);

    col = aces(col);
    col = pow(col, 1.0 / 2.2);
    // Its foot sinks into the fog bank, which drifts as the fog does.
    float foot = smoothstep(-.25, -1.2, e.y);
    float drift = vnoise(float3(e.x * 2.2 + Look.z * .25, e.y * 3.0, Look.z * .15 + 5.0));
    col = lerp(col, FOG, Look.x * foot * (.4 + .6 * drift) * .7);
    return float4(col * cover, cover);
}
