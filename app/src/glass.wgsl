// The window's backdrop, and glass panels that bend it.
//
// The backdrop is a formula, so a panel can look it up at any point and at any blur. That gives
// refraction without copying or blurring textures.

struct Panel {
    // Corners in points: left, top, right, bottom.
    rect: vec4f,
    tint: vec4f,
    screen: vec2f,
    pointer: vec2f,
    pixels_per_point: f32,
    radius: f32,
    // How strongly the pointer lights the glass, 0..1.
    lit: f32,
    // 0 draws the backdrop, 1 a glass panel.
    glass: f32,
    // Brightness of the backdrop, 0..1.
    light: f32,
    to_linear: f32,
    unused: vec2f,
}

@group(0) @binding(0) var<uniform> panel: Panel;

const INK = vec3f(0.036, 0.040, 0.043);
const CORAL = vec3f(0.95, 0.27, 0.22);
const AMBER = vec3f(1.0, 0.66, 0.36);
const BONE = vec3f(1.0, 0.93, 0.84);
const PINE = vec3f(0.07, 0.36, 0.33);

const LENS = 26.0;
const BEND = 64.0;
const BLUR = 20.0;
const VIVID = 1.7;
const GAIN = 1.15;
const SHADOW = 26.0;

@vertex
fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

// A band of threads that narrows and widens as it crosses the window.
// `at.y` and `blur` are shares of the window's height.
fn band(at: vec2f, blur: f32, centre: f32, width: f32, threads: f32, turn: f32) -> vec2f {
    let across = (at.y - centre) / width;
    let edge = 0.05 + blur / width;
    let inside = smoothstep(1.0 + edge, 1.0 - edge, abs(across));
    // Blurring a stripe pattern only lowers its contrast.
    let pitch = width / threads;
    let contrast = exp(-2.5 * blur * blur / (pitch * pitch));
    let stripe = 0.5 + 0.5 * cos(across * threads * 6.2832);
    let thread = mix(0.42, pow(stripe, 1.6), contrast);
    // Folds in the cloth.
    let fold = 0.5 + 0.5 * cos(across * 2.6 + turn);
    return vec2f(inside * thread * (0.12 + 0.88 * fold * fold), fold);
}

fn backdrop(point: vec2f, blur_points: f32) -> vec3f {
    // Sized for a 1180 x 760 window. Smaller ones squeeze it sideways only, so it stays behind
    // the same rows.
    let height = max(panel.screen.y, 760.0);
    let at = vec2f(point.x / panel.screen.x * 1.553, point.y / height);
    let blur = blur_points / height;
    let x = at.x;
    let weft = band(at, blur, 0.86 - 0.16 * sin(x * 2.0 + 0.4), 0.20 + 0.08 * cos(x * 2.1), 15.0, x * 3.0);
    let warp = band(at, blur, 0.66 - 0.32 * x + 0.12 * sin(x * 4.2 - 0.6), 0.27 + 0.11 * cos(x * 3.1 + 0.4), 26.0, x * 4.0 + 0.6);
    let warm = mix(CORAL, mix(AMBER, BONE, warp.y * warp.y * 0.6), smoothstep(0.35, 1.0, warp.y));
    var colour = INK + PINE * weft.x * 0.5;
    colour = mix(colour, warm, warp.x * 0.86);
    return mix(INK, colour, panel.light);
}

fn distance_to(point: vec2f) -> f32 {
    let half_size = (panel.rect.zw - panel.rect.xy) * 0.5;
    let radius = min(panel.radius, min(half_size.x, half_size.y));
    let q = abs(point - (panel.rect.xy + panel.rect.zw) * 0.5) - half_size + radius;
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

fn encode(colour: vec4f) -> vec4f {
    if panel.to_linear > 0.5 {
        return vec4f(pow(colour.rgb, vec3f(2.2)), colour.a);
    }
    return colour;
}

// Hides the steps an 8-bit screen shows in dark, slow gradients.
fn dither(pixel: vec2f) -> f32 {
    return (fract(52.9829189 * fract(dot(pixel, vec2f(0.06711056, 0.00583715)))) - 0.5) / 255.0;
}

@fragment
fn fragment(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let point = pixel.xy / panel.pixels_per_point;
    if panel.glass < 0.5 {
        return encode(vec4f(backdrop(point, 1.0) + dither(pixel.xy), 1.0));
    }

    let d = distance_to(point);
    let step = vec2f(0.5, 0.0);
    let outward = normalize(vec2f(
        distance_to(point + step.xy) - distance_to(point - step.xy),
        distance_to(point + step.yx) - distance_to(point - step.yx),
    ) + vec2f(1e-5));
    let cover = clamp(0.5 - d * panel.pixels_per_point, 0.0, 1.0);

    // The rim works as a lens. The middle is frosted.
    let rim = clamp(1.0 + d / LENS, 0.0, 1.0);
    let bend = outward * rim * rim * rim * BEND;
    let blur = mix(BLUR, 3.0, rim * rim);
    let seen = vec3f(
        backdrop(point - bend * 0.94, blur).r,
        backdrop(point - bend, blur).g,
        backdrop(point - bend * 1.07, blur).b,
    );
    // Blur and tint both dull colours, so bring some back.
    let grey = vec3f(dot(seen, vec3f(0.30, 0.59, 0.11)));
    let vivid = max(mix(grey, seen, VIVID) * GAIN, vec3f(0.0));
    var colour = mix(vivid, panel.tint.rgb, panel.tint.a);

    // Light comes from the top left and leaves at the bottom right.
    let facing = dot(outward, normalize(vec2f(-0.55, -0.84)));
    let line = smoothstep(-1.6, -0.2, d);
    let shine = 0.10 + 0.62 * pow(max(facing, 0.0), 2.0) + 0.30 * pow(max(-facing, 0.0), 3.0);
    colour += BONE * line * shine;
    colour += BONE * 0.05 * rim * rim * max(facing, 0.0);
    let reach = length(point - panel.pointer) / 130.0;
    colour += BONE * panel.lit * exp(-reach * reach) * (0.10 + 0.5 * line);

    let below = distance_to(point - vec2f(0.0, 7.0));
    let shadow = 0.30 * pow(clamp(1.0 - below / SHADOW, 0.0, 1.0), 2.0) * (1.0 - cover);
    let rgb = clamp(colour + dither(pixel.xy), vec3f(0.0), vec3f(1.0));
    return encode(vec4f(rgb * cover, cover + shadow));
}
