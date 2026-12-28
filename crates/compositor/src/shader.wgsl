// Draws one finished video frame in a single pass. All positions are canvas pixels.

struct Uniforms {
    canvas: vec4f,        // width, height, camera fills canvas, swap red and blue
    bg0: vec4f,
    bg1: vec4f,
    frame: vec4f,         // x, y, width, height of the recording
    frame_style: vec4f,   // corner radius, shadow alpha, shadow spread, inset width
    view: vec4f,          // zoom centre x, y, scale, minification (source pixels per canvas pixel)
    view_prev: vec4f,     // the same a shutter time earlier; w = motion blur samples
    crop: vec4f,          // recorded part of the screen texture: x, y, width, height
    cursor: vec4f,        // x, y, size, alpha
    effect: vec4f,        // kind, count, unit, unused
    clicks: array<vec4f, 8>, // x, y, progress
    cam: vec4f,           // centre x, y, half width, half height
    cam_style: vec4f,     // corner radius, shadow alpha, mirror, background mode
    cam_fit: vec4f,       // visible share of the camera picture x, y; blur; camera visible
    cam_bg0: vec4f,
    cam_bg1: vec4f,
    backdrop_fit: vec4f,  // visible share of the backdrop picture x, y
}

const BG_ORIGINAL = 0.0;
const BG_BLUR = 1.0;
const BG_REMOVE = 2.0;
const BG_COLOUR = 3.0;
const BG_IMAGE = 4.0;

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var screen_tex: texture_2d<f32>;
@group(0) @binding(3) var camera_tex: texture_2d<f32>;
@group(0) @binding(4) var matte_tex: texture_2d<f32>;
@group(0) @binding(5) var room_tex: texture_2d<f32>;
@group(0) @binding(6) var backdrop_tex: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    // One triangle that covers the canvas.
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * 2.0 - 1.0, 0.0, 1.0);
}

fn over(base: vec3f, c: vec3f, a: f32) -> vec3f {
    return mix(base, c, clamp(a, 0.0, 1.0));
}

/// Signed distance to a rounded box: negative inside.
fn sd_box(p: vec2f, half: vec2f, r: f32) -> f32 {
    let q = abs(p) - half + r;
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn cover(sd: f32) -> f32 {
    return clamp(0.5 - sd, 0.0, 1.0);
}

/// Soft shadow falling off over `spread` pixels around a shape.
fn shadow(sd: f32, spread: f32) -> f32 {
    let k = 1.0 - clamp((sd + spread * 0.5) / (spread * 1.5), 0.0, 1.0);
    return k * k * (3.0 - 2.0 * k);
}

fn diagonal(p: vec2f, size: vec2f, a: vec3f, b: vec3f) -> vec3f {
    return mix(a, b, clamp(dot(p, size) / dot(size, size), 0.0, 1.0));
}

// ---------- recording ----------

fn screen_at(uv: vec2f) -> vec3f {
    let inside = clamp(uv, vec2f(0.0), vec2f(1.0));
    return textureSampleLevel(screen_tex, samp, u.crop.xy + inside * u.crop.zw, 0.0).rgb;
}

fn screen_colour(p: vec2f) -> vec3f {
    let f = (p - u.frame.xy) / u.frame.zw - 0.5;
    let n = i32(max(u.view_prev.w, 1.0));
    var sum = vec3f(0.0);
    for (var i = 0; i < n; i++) {
        let v = mix(u.view.xyz, u.view_prev.xyz, f32(i) / f32(n));
        let uv = v.xy + f / v.z;
        if (u.view.w > 1.25) {
            // Shrinking: average four spots inside the pixel so text does not shimmer.
            let d = 0.25 / (u.frame.zw * v.z);
            sum += (screen_at(uv + d * vec2f(1.0, 0.5)) + screen_at(uv + d * vec2f(-0.5, 1.0))
                + screen_at(uv + d * vec2f(-1.0, -0.5)) + screen_at(uv + d * vec2f(0.5, -1.0))) * 0.25;
        } else {
            sum += screen_at(uv);
        }
    }
    return sum / f32(n);
}

// ---------- click effects ----------

const BLUE = vec3f(0.34, 0.52, 1.0);
const WHITE = vec3f(1.0);

fn segment(p: vec2f, a: vec2f, b: vec2f) -> f32 {
    let ab = b - a;
    let k = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-6), 0.0, 1.0);
    return length(p - a - ab * k);
}

fn firework_colour(i: i32) -> vec3f {
    switch (i % 6) {
        case 0: { return vec3f(0.0, 0.22, 1.0); }
        case 1: { return vec3f(1.0, 0.54, 0.0); }
        case 2: { return vec3f(1.0, 0.84, 0.0); }
        case 3: { return vec3f(0.0, 1.0, 1.0); }
        case 4: { return vec3f(1.0, 0.0, 0.9); }
        default: { return vec3f(0.8, 1.0, 0.0); }
    }
}

fn click_effect(base: vec3f, p: vec2f, click: vec4f) -> vec3f {
    let k = click.z;
    let unit = u.effect.z;
    let fade = 1.0 - k;
    let ease = 1.0 - fade * fade * fade;
    let d = length(p - click.xy);
    var c = base;
    switch (i32(u.effect.x)) {
        case 1: { c = over(c, BLUE, 0.45 * fade * cover(d - unit * (10.0 + 26.0 * ease))); }
        case 2: {
            for (var i = 0; i < 2; i++) {
                let delay = 0.25 * f32(i);
                let kk = clamp((k - delay) / (1.0 - delay), 0.0, 1.0);
                if (kk > 0.0) {
                    let r = unit * (8.0 + 44.0 * (1.0 - pow(1.0 - kk, 3.0)));
                    c = over(c, WHITE, 0.9 * (1.0 - kk) * cover(abs(d - r) - unit * (4.0 - f32(i)) * 0.5));
                }
            }
        }
        case 3: {
            let r = unit * (14.0 + 22.0 * ease);
            c = over(c, BLUE, 0.9 * fade * cover(abs(d - r) - (unit * 7.0 * fade + 1.0) * 0.5));
        }
        case 4: {
            for (var i = 0; i < 4; i++) {
                let r = unit * (12.0 + 70.0 * ease) * (1.0 - f32(i) * 0.18);
                c = over(c, WHITE, 0.12 * fade * cover(d - r));
            }
        }
        case 5: {
            let hump = 1.0 - (k * 2.0 - 1.0) * (k * 2.0 - 1.0);
            c = over(c, vec3f(0.0), 0.45 * hump * (1.0 - cover(d - unit * (120.0 - 40.0 * ease))));
        }
        case 6: {
            let r0 = unit * (6.0 + 30.0 * ease);
            let r1 = r0 + unit * 12.0 * fade;
            for (var i = 0; i < 12; i++) {
                let a = f32(i) / 12.0 * 6.2831853;
                let dir = vec2f(cos(a), sin(a));
                let sd = segment(p, click.xy + dir * r0, click.xy + dir * r1) - unit * 1.5;
                c = over(c, firework_colour(i), fade * cover(sd));
            }
        }
        default: {}
    }
    return c;
}

// ---------- cursor ----------

/// Distance to the arrow, whose tip is at the origin; the outline is 18 units tall.
fn sd_arrow(p: vec2f) -> f32 {
    var pts = array<vec2f, 7>(
        vec2f(0.0, 0.0), vec2f(0.0, 15.5), vec2f(3.8, 12.0), vec2f(6.6, 18.0),
        vec2f(9.2, 16.9), vec2f(6.5, 11.0), vec2f(11.6, 11.0)
    );
    var d = 1e9;
    var s = 1.0;
    var j = 6;
    for (var i = 0; i < 7; i++) {
        let e = pts[j] - pts[i];
        let w = p - pts[i];
        let b = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0);
        d = min(d, dot(b, b));
        let c = vec3<bool>(p.y >= pts[i].y, p.y < pts[j].y, e.x * w.y > e.y * w.x);
        if (all(c) || !any(c)) {
            s = -s;
        }
        j = i;
    }
    return s * sqrt(d);
}

fn draw_cursor(base: vec3f, p: vec2f) -> vec3f {
    let size = u.cursor.z;
    let k = size / 18.0;
    let q = p - u.cursor.xy;
    if (any(q < vec2f(-size)) || any(q > vec2f(size * 2.0))) {
        return base;
    }
    let drop = sd_arrow((q - vec2f(size * 0.05, size * 0.1)) / k) * k;
    var c = over(base, vec3f(0.0), 0.35 * u.cursor.w * shadow(drop, size * 0.22));
    let sd = sd_arrow(q / k) * k;
    let edge = max(size * 0.045, 0.6);
    c = over(c, WHITE, u.cursor.w * cover(sd - edge));
    return over(c, vec3f(0.06, 0.06, 0.07), u.cursor.w * cover(sd + edge));
}

// ---------- camera ----------

/// How much of this pixel is the person. The matte is small, so neighbouring matte values
/// are weighted by how close their colour is: the edge snaps to the real outline.
fn person(uv: vec2f, colour: vec3f) -> f32 {
    let texel = 1.0 / vec2f(textureDimensions(matte_tex));
    var sum = 0.0;
    var total = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let o = vec2f(f32(x), f32(y));
            let at = uv + o * texel;
            let diff = textureSampleLevel(camera_tex, samp, at, 0.0).rgb - colour;
            let w = exp(-dot(diff, diff) * 40.0 - dot(o, o) * 0.22);
            sum += w * textureSampleLevel(matte_tex, samp, at, 0.0).r;
            total += w;
        }
    }
    return smoothstep(0.3, 0.8, sum / total);
}

fn blurred_room(uv: vec2f) -> vec3f {
    let size = vec2f(textureDimensions(room_tex));
    let r = (0.5 + 5.0 * u.cam_fit.z) / size.x;
    let step = vec2f(r, r * size.x / size.y);
    var sum = vec3f(0.0);
    var total = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let o = vec2f(f32(x), f32(y));
            let w = exp(-dot(o, o) * 0.3);
            sum += w * textureSampleLevel(room_tex, samp, uv + o * step, 0.0).rgb;
            total += w;
        }
    }
    return sum / total;
}

fn draw_camera(base: vec3f, p: vec2f) -> vec3f {
    let q = p - u.cam.xy;
    let half = u.cam.zw;
    let mode = u.cam_style.w;
    let sd = sd_box(q, half, u.cam_style.x);
    var c = base;
    if (u.cam_style.y > 0.0) {
        let spread = min(half.x, half.y) * 0.35;
        let drop = sd_box(q - vec2f(0.0, spread * 0.3), half, u.cam_style.x);
        c = over(c, vec3f(0.0), u.cam_style.y * shadow(drop, spread));
    }
    if (sd > 0.5) {
        return c;
    }
    let unit = q / half * 0.5; // -0.5..0.5 across the shape
    var at = unit;
    if (u.cam_style.z > 0.5) {
        at.x = -at.x;
    }
    let uv = at * u.cam_fit.xy + 0.5;
    let live = textureSampleLevel(camera_tex, samp, uv, 0.0).rgb;
    var alpha = cover(sd);
    var colour = live;
    if (mode != BG_ORIGINAL) {
        let who = person(uv, live);
        if (mode == BG_REMOVE) {
            alpha *= who;
        } else {
            var behind = diagonal(q + half, half * 2.0, u.cam_bg0.rgb, u.cam_bg1.rgb);
            if (mode == BG_BLUR) {
                behind = blurred_room(uv);
            } else if (mode == BG_IMAGE) {
                behind = textureSampleLevel(backdrop_tex, samp, unit * u.backdrop_fit.xy + 0.5, 0.0).rgb;
            }
            colour = mix(behind, live, who);
        }
    }
    return over(c, colour, alpha);
}

@fragment
fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = pos.xy;
    var c = diagonal(p, u.canvas.xy, u.bg0.rgb, u.bg1.rgb);
    if (u.canvas.z < 0.5) {
        let half = u.frame.zw * 0.5;
        let centre = u.frame.xy + half;
        let radius = u.frame_style.x;
        if (u.frame_style.y > 0.0) {
            let spread = u.frame_style.z;
            let drop = sd_box(p - centre - vec2f(0.0, spread * 0.35), half, radius);
            c = over(c, vec3f(0.0), u.frame_style.y * shadow(drop, spread));
        }
        let sd = sd_box(p - centre, half, radius);
        if (sd < 0.5) {
            var s = screen_colour(p);
            if (u.frame_style.w > 0.0) {
                s = over(s, WHITE, 0.35 * cover(-sd - u.frame_style.w));
            }
            for (var i = 0; i < i32(u.effect.y); i++) {
                s = click_effect(s, p, u.clicks[i]);
            }
            if (u.cursor.w > 0.02) {
                s = draw_cursor(s, p);
            }
            c = over(c, s, cover(sd));
        }
    }
    if (u.cam_fit.w > 0.5) {
        c = draw_camera(c, p);
    }
    if (u.canvas.w > 0.5) {
        c = c.bgr;
    }
    return vec4f(c, 1.0);
}
