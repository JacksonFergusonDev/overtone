// The deck view: one quad per panel and control, each shaped with signed
// distance fields and lit by one soft key light from the top left.
//
// Lengths are in the layout's design units, measured from the quad's center
// with y downward. `px` is one picture pixel in those units. Colors are linear
// and premultiplied.

struct View {
    // Picture width and height in pixels, and pixels per design unit.
    size: vec4f,
}

struct Item {
    // Center and half size in picture pixels.
    rect: vec4f,
    // Kind, value, lit, and an extra that each kind reads its own way.
    params: vec4f,
    color: vec4f,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> items: array<Item>;

/// The middle of the badge from its panel's corner, as in `deck/layout.rs`.
const BADGE_CENTER: f32 = 30.0;
const PANEL: u32 = 0u;
const PLATTER: u32 = 1u;
const KNOB: u32 = 2u;
const FADER: u32 = 3u;
const TEMPO: u32 = 4u;
const LOOP: u32 = 5u;
const CROSSFADER: u32 = 6u;

// Room around a control for its shadow, ticks and glow.
const PAD: f32 = 24.0;
const LIGHT: vec2f = vec2f(-0.55, -0.83);
const WHITE: vec3f = vec3f(0.82, 0.84, 0.88);

struct Varying {
    @builtin(position) position: vec4f,
    @location(0) at: vec2f,
    @location(1) @interpolate(flat) item: u32,
}

@vertex
fn vertex(@builtin(vertex_index) corner: u32, @builtin(instance_index) index: u32) -> Varying {
    let item = items[index];
    let scale = view.size.z;
    let sign = vec2f(f32(corner & 1u), f32(corner >> 1u)) * 2.0 - 1.0;
    let offset = sign * (item.rect.zw + vec2f(PAD * scale));
    let pixel = item.rect.xy + offset;
    var out: Varying;
    out.position = vec4f(
        pixel.x / view.size.x * 2.0 - 1.0,
        1.0 - pixel.y / view.size.y * 2.0,
        0.0,
        1.0,
    );
    out.at = offset / scale;
    out.item = index;
    return out;
}

fn hash(p: vec2f) -> f32 {
    var q = fract(vec3f(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn value_noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(hash(i), hash(i + vec2f(1.0, 0.0)), u.x),
        mix(hash(i + vec2f(0.0, 1.0)), hash(i + vec2f(1.0, 1.0)), u.x),
        u.y,
    );
}

fn rounded(p: vec2f, half: vec2f, radius: f32) -> f32 {
    let q = abs(p) - half + vec2f(radius);
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

fn capsule(p: vec2f, a: vec2f, b: vec2f, radius: f32) -> f32 {
    let along = b - a;
    let t = clamp(dot(p - a, along) / max(dot(along, along), 1e-4), 0.0, 1.0);
    return length(p - a - along * t) - radius;
}

// Coverage of the inside of a distance, one pixel wide.
fn cover(d: f32, px: f32) -> f32 {
    return clamp(0.5 - d / px, 0.0, 1.0);
}

fn soft(d: f32, blur: f32) -> f32 {
    return 1.0 - smoothstep(-blur, blur, d);
}

fn over(below: vec4f, color: vec3f, alpha: f32) -> vec4f {
    let a = clamp(alpha, 0.0, 1.0);
    return vec4f(color * a, a) + below * (1.0 - a);
}

// The outward direction of a distance field's edge, from two near samples.
fn facing(p: vec2f) -> vec2f {
    return p / max(length(p), 1e-4);
}

// Degrees clockwise from noon.
fn clock_angle(p: vec2f) -> f32 {
    return degrees(atan2(p.x, -p.y));
}

fn heading(angle: f32) -> vec2f {
    let a = radians(angle);
    return vec2f(sin(a), -cos(a));
}

fn turned(p: vec2f, angle: f32) -> vec2f {
    let a = radians(angle);
    let c = cos(a);
    let s = sin(a);
    return vec2f(c * p.x + s * p.y, -s * p.x + c * p.y);
}

// Brushed metal: long fine streaks, faded away when a pixel can't hold them.
fn brushed(p: vec2f, px: f32) -> f32 {
    let streak = value_noise(vec2f(p.x * 0.012, p.y * 0.75)) - 0.5;
    let fine = value_noise(vec2f(p.x * 0.05, p.y * 1.9)) - 0.5;
    return streak * clamp(1.6 - px * 0.6, 0.0, 1.0) + 0.5 * fine * clamp(1.0 - px, 0.0, 1.0);
}

fn panel(p: vec2f, half: vec2f, px: f32, color: vec3f, mixer: bool) -> vec4f {
    var out = vec4f(0.0);
    let d = rounded(p, half, 16.0);
    out = over(out, vec3f(0.0), 0.55 * soft(rounded(p - vec2f(0.0, 7.0), half, 18.0), 16.0));

    let across = (p.x / half.x) * 0.35 + (p.y / half.y);
    var metal = mix(vec3f(0.0250, 0.0275, 0.0345), vec3f(0.0105, 0.0118, 0.0160), clamp(across * 0.5 + 0.5, 0.0, 1.0));
    metal *= 1.0 + 0.22 * brushed(p, px);
    // A chamfered edge catches the light on the side that faces it.
    let normal = facing(p / half);
    let rim = smoothstep(-3.5, -0.5, d);
    metal += rim * (max(dot(normal, LIGHT), 0.0) * 0.085 + 0.006);
    metal *= 1.0 - rim * max(-dot(normal, LIGHT), 0.0) * 0.6;
    out = over(out, metal, cover(d, px));

    if mixer {
        // The channel divider, a groove down the middle.
        let groove = rounded(p - vec2f(0.0, -32.0), vec2f(0.9, 176.0), 0.9);
        out = over(out, vec3f(0.002), 0.9 * cover(groove, px));
        let lip = rounded(p - vec2f(1.8, -32.0), vec2f(0.5, 176.0), 0.5);
        out = over(out, vec3f(0.06), 0.5 * cover(lip, px));
    } else {
        // The plate the deck's letter sits on, edged in its color.
        let badge = p - vec2f(BADGE_CENTER) + half;
        let b = rounded(badge, vec2f(21.0), 8.0);
        out = over(out, vec3f(0.004, 0.0045, 0.007), cover(b, px));
        out = over(out, color, 0.8 * cover(abs(b + 1.0) - 1.1, px));
    }
    return out;
}

fn platter(p: vec2f, radius: f32, px: f32, angle: f32, lit: f32, color: vec3f) -> vec4f {
    var out = vec4f(0.0);
    let r = length(p);
    let normal = facing(p);
    let lighting = dot(normal, LIGHT);

    out = over(out, vec3f(0.0), 0.65 * soft(length(p - vec2f(4.0, 10.0)) - radius - 1.0, 14.0));
    // A deck pulled off normal speed by a move: a quiet ring in its color.
    out = over(out, color, lit * 0.22 * soft(abs(r - radius - 3.0) - 2.0, 7.0));
    out = over(out, color, lit * 0.9 * cover(abs(r - radius - 3.0) - 1.4, px));

    // The platter's machined rim.
    let conical = pow(abs(dot(normal, vec2f(0.7, 0.71))), 10.0);
    var rim = vec3f(0.075, 0.08, 0.092) * (1.0 + 0.5 * lighting) + vec3f(0.16) * conical;
    rim *= 1.0 + 0.25 * (value_noise(vec2f(r * 1.7, 0.5)) - 0.5) * clamp(1.5 - px, 0.0, 1.0);
    out = over(out, rim, cover(r - radius, px));
    // Strobe marks cut into it.
    let step = 360.0 / 72.0;
    let around = abs(fract(clock_angle(p) / step) - 0.5) * step;
    let notch = max(abs(r - radius + 5.0) - 2.4, radians(around - 0.9) * r);
    out = over(out, vec3f(0.34, 0.36, 0.40), 0.75 * cover(notch, px));

    // The record: black, grooved, with two soft reflections that stay put.
    let record = radius - 11.0;
    out = over(out, vec3f(0.0015), cover(r - record - 2.0, px));
    var vinyl = vec3f(0.0055, 0.0058, 0.0070);
    let grooves = sin(r * 1.85) * clamp(1.3 - px * 0.7, 0.0, 1.0);
    let bands = value_noise(vec2f(r * 0.16, 3.0)) - 0.5;
    vinyl *= 1.0 + 0.45 * grooves + 0.9 * bands;
    let sheen = pow(max(dot(normal, heading(-48.0)), 0.0), 18.0) + 0.6 * pow(max(dot(normal, heading(128.0)), 0.0), 18.0);
    vinyl += vec3f(0.020, 0.022, 0.030) * sheen * (1.0 + 0.9 * grooves + bands);
    let body = cover(r - record, px) * cover(47.0 - r, px);
    out = over(out, vinyl, body);

    // The center label turns with the record.
    let spun = turned(p, angle);
    var label = color * 0.30 * (1.0 + 0.35 * lighting * r / 47.0);
    let half_moon = smoothstep(-px, px, spun.y);
    label *= 1.0 - 0.22 * half_moon;
    out = over(out, label, cover(r - 47.0, px));
    out = over(out, color * 0.9, cover(abs(r - 45.0) - 1.0, px));

    // The position mark: a white line on the record and a dot on the label.
    let line = capsule(spun, vec2f(0.0, -54.0), vec2f(0.0, -(record - 7.0)), 3.4);
    out = over(out, vec3f(0.0), 0.7 * soft(line - 1.0, 2.5));
    out = over(out, WHITE, cover(line, px));
    out = over(out, WHITE, cover(length(spun - vec2f(0.0, -29.0)) - 7.0, px));

    // Spindle.
    out = over(out, vec3f(0.0), 0.6 * soft(length(p - vec2f(2.0, 3.0)) - 8.0, 3.0));
    let spindle = vec3f(0.16, 0.17, 0.19) + vec3f(0.35) * pow(max(dot(normal, LIGHT), 0.0), 3.0);
    out = over(out, spindle, cover(r - 7.5, px));
    return out;
}

fn knob(p: vec2f, radius: f32, px: f32, value: f32, home: f32, lit: f32, color: vec3f) -> vec4f {
    var out = vec4f(0.0);
    let r = length(p);
    let normal = facing(p);
    let lighting = dot(normal, LIGHT);
    let at = clock_angle(p);

    out = over(out, vec3f(0.0), 0.7 * soft(length(p - vec2f(3.0, 6.0)) - radius, 7.0));
    out = over(out, color, lit * 0.16 * soft(r - radius - 4.0, 9.0));

    // Scale ticks, with a longer one at noon and one where the arc starts.
    let nearest = clamp(round(at / 30.0), -5.0, 5.0) * 30.0;
    let along = dot(p, heading(nearest));
    let across = abs(dot(p, heading(nearest + 90.0)));
    let major = abs(nearest) < 1.0;
    let outer = radius + select(8.0, 10.0, major);
    let tick = max(max(radius + 5.5 - along, along - outer), across - select(0.7, 1.3, major));
    out = over(out, vec3f(0.16, 0.17, 0.20), select(0.7, 1.0, major) * cover(tick, px));

    // An arc from home to where the knob stands.
    let low = min(value, home);
    let high = max(value, home);
    if high - low > 1.5 {
        let middle = 0.5 * (low + high);
        let from_middle = abs(at - middle - 360.0 * round((at - middle) / 360.0));
        let arc = max(abs(r - radius - 3.6) - 1.7, radians(from_middle - 0.5 * (high - low)) * r);
        let ink = mix(vec3f(0.30, 0.32, 0.37), color, lit);
        out = over(out, ink, cover(arc, px));
    }

    // The rubber skirt, knurled, turning with the knob.
    var skirt = vec3f(0.017, 0.018, 0.022) * (1.0 + 0.9 * lighting);
    let ridge = cos(radians((at - value) * 26.0)) * clamp(1.6 - px * 0.7, 0.0, 1.0);
    skirt *= 1.0 + 0.55 * ridge * smoothstep(radius * 0.74, radius * 0.86, r);
    skirt += vec3f(0.075) * max(lighting, 0.0) * smoothstep(radius - 3.0, radius - 0.5, r);
    out = over(out, skirt, cover(r - radius, px));

    // The metal cap, with a shadow onto the skirt and a conical highlight.
    let cap = radius * 0.74;
    out = over(out, vec3f(0.0), 0.55 * soft(length(p - vec2f(1.5, 3.0)) - cap, 3.0) * cover(r - radius, px));
    let sweep = pow(abs(dot(normal, vec2f(0.6, 0.8))), 7.0) * smoothstep(0.0, cap * 0.7, r);
    var face = vec3f(0.040, 0.043, 0.052) * (1.0 + 0.45 * lighting * r / cap) + vec3f(0.050) * sweep;
    face += vec3f(0.13) * max(lighting, 0.0) * smoothstep(cap - 2.6, cap - 0.3, r);
    out = over(out, face, cover(r - cap, px));

    // The pointer, the thing you read.
    let tip = heading(value);
    let pointer = capsule(p, tip * radius * 0.20, tip * radius * 0.92, max(2.5, 1.1 * px));
    out = over(out, vec3f(0.0), 0.85 * cover(pointer - 1.6, px));
    out = over(out, WHITE, cover(pointer, px));
    return out;
}

// A fader lying along y, with its cap `travel` from the middle.
fn slider(p: vec2f, half: vec2f, px: f32, travel: f32, cap_half: vec2f, lit: f32, color: vec3f) -> vec4f {
    var out = vec4f(0.0);
    let slot = rounded(p, vec2f(3.6, half.y - 3.0), 3.6);
    out = over(out, vec3f(0.075), 0.6 * cover(rounded(p - vec2f(0.8, 1.0), vec2f(3.6, half.y - 3.0), 3.6), px));
    out = over(out, vec3f(0.0008), cover(slot, px));

    let at = p - vec2f(0.0, travel);
    out = over(out, vec3f(0.0), 0.65 * soft(rounded(at - vec2f(2.5, 5.0), cap_half, 4.0), 5.0));
    out = over(out, color, lit * 0.22 * soft(rounded(at, cap_half, 4.0) - 3.0, 8.0));
    let d = rounded(at, cap_half, 3.5);
    let slope = at.y / cap_half.y;
    // Hollowed across the middle, so the top half is lit and the lower shaded.
    var body = vec3f(0.060, 0.064, 0.076) * (1.0 - 0.35 * slope);
    body += vec3f(0.14) * smoothstep(-2.4, -0.4, d) * step(slope, 0.0);
    body *= 1.0 - 0.6 * smoothstep(-2.4, -0.4, d) * step(0.0, slope);
    body *= 1.0 + 0.2 * brushed(at, px);
    out = over(out, body, cover(d, px));
    let mark = rounded(at, vec2f(cap_half.x - 1.5, max(1.5, 0.8 * px)), 0.8);
    out = over(out, mix(WHITE, color, lit * 0.75), cover(mark, px));
    return out;
}

fn fader_ticks(p: vec2f, half: vec2f, px: f32, count: f32, reach: f32) -> vec4f {
    var out = vec4f(0.0);
    let span = half.y - reach;
    let index = clamp(round((p.y / span) * count * 0.5 + count * 0.5), 0.0, count);
    let y = (index - count * 0.5) / (count * 0.5) * span;
    let line = max(abs(p.y - y) - 0.7, max(8.0 - abs(p.x), abs(p.x) - 13.0));
    out = over(out, vec3f(0.14, 0.15, 0.18), cover(line, px));
    return out;
}

fn segment(p: vec2f, a: vec2f, b: vec2f) -> f32 {
    return capsule(p, a, b, 1.7);
}

// A seven-segment digit 12 wide and 24 tall: 1, 2, 4 or 8.
fn digit(p: vec2f, which: i32) -> f32 {
    let tl = vec2f(-6.0, -12.0);
    let tr = vec2f(6.0, -12.0);
    let ml = vec2f(-6.0, 0.0);
    let mr = vec2f(6.0, 0.0);
    let bl = vec2f(-6.0, 12.0);
    let br = vec2f(6.0, 12.0);
    if which == 1 {
        return min(segment(p, vec2f(1.0, -12.0), vec2f(1.0, 12.0)), segment(p, vec2f(-4.0, -7.0), vec2f(1.0, -12.0)));
    }
    if which == 2 {
        return min(min(segment(p, tl, tr), segment(p, tr, mr)), min(min(segment(p, mr, ml), segment(p, ml, bl)), segment(p, bl, br)));
    }
    if which == 4 {
        return min(segment(p, tl, ml), min(segment(p, ml, mr), segment(p, tr, br)));
    }
    return min(min(min(segment(p, tl, tr), segment(p, bl, br)), min(segment(p, tl, bl), segment(p, tr, br))), segment(p, ml, mr));
}

fn loop_display(p: vec2f, half: vec2f, px: f32, beats: f32, color: vec3f) -> vec4f {
    var out = vec4f(0.0);
    let d = rounded(p, half, 7.0);
    out = over(out, vec3f(0.065), 0.5 * cover(rounded(p - vec2f(0.0, 1.5), half, 7.0), px));
    out = over(out, vec3f(0.0018, 0.0024, 0.0040), cover(d, px));

    let on = beats > 0.01;
    var shape = 1e3;
    if !on {
        shape = min(segment(p, vec2f(-14.0, 0.0), vec2f(-6.0, 0.0)), segment(p, vec2f(6.0, 0.0), vec2f(14.0, 0.0)));
    } else if beats > 0.75 {
        shape = digit(p, 1);
    } else {
        var under = 8;
        if beats > 0.375 {
            under = 2;
        } else if beats > 0.1875 {
            under = 4;
        }
        shape = min(digit(p - vec2f(-19.0, 0.0), 1), digit(p - vec2f(19.0, 0.0), under));
        shape = min(shape, segment(p, vec2f(-4.0, 13.0), vec2f(4.0, -13.0)));
    }
    let ink = select(vec3f(0.07, 0.08, 0.11), color, on);
    out = over(out, color, select(0.0, 0.18, on) * soft(shape - 1.0, 6.0) * cover(d, px));
    out = over(out, ink, cover(shape, px));
    return out;
}

fn plus_minus(p: vec2f, px: f32, plus: bool) -> f32 {
    var shape = capsule(p, vec2f(-3.5, 0.0), vec2f(3.5, 0.0), 0.8);
    if plus {
        shape = min(shape, capsule(p, vec2f(0.0, -3.5), vec2f(0.0, 3.5), 0.8));
    }
    return cover(shape, px);
}

@fragment
fn fragment(in: Varying) -> @location(0) vec4f {
    let item = items[in.item];
    let scale = view.size.z;
    let px = 1.0 / max(scale, 1e-3);
    let half = item.rect.zw / scale;
    let p = in.at;
    let kind = u32(item.params.x);
    let value = item.params.y;
    let lit = item.params.z;
    let extra = item.params.w;
    let color = item.color.rgb;

    var out = vec4f(0.0);
    switch kind {
        case PANEL: {
            out = panel(p, half, px, color, extra > 0.5);
        }
        case PLATTER: {
            out = platter(p, half.x - 4.0, px, value, lit, color);
        }
        case KNOB: {
            out = knob(p, half.x, px, value, extra, lit, color);
        }
        case FADER: {
            out = fader_ticks(p, half, px, 10.0, 11.0);
            let travel = (0.5 - value) * 2.0 * (half.y - 11.0);
            let cap = slider(p, half, px, travel, vec2f(half.x - 2.0, 10.0), lit, color);
            out = cap + out * (1.0 - cap.a);
        }
        case TEMPO: {
            // Down is faster, as on a club deck.
            let travel = value * (half.y - 14.0);
            let centre = rounded(p, vec2f(half.x - 1.0, 0.8), 0.8);
            out = over(out, vec3f(0.30, 0.32, 0.37), cover(centre, px));
            let cap = slider(p, half, px, travel, vec2f(half.x - 3.0, 12.0), lit, color);
            out = cap + out * (1.0 - cap.a);
            out = over(out, vec3f(0.34, 0.36, 0.42), plus_minus(p - vec2f(-half.x - 5.0, -half.y + 8.0), px, false));
            out = over(out, vec3f(0.34, 0.36, 0.42), plus_minus(p - vec2f(-half.x - 5.0, half.y - 8.0), px, true));
        }
        case LOOP: {
            out = loop_display(p, half, px, value, color);
        }
        case CROSSFADER: {
            let q = p.yx;
            let h = half.yx;
            out = fader_ticks(q, h, px, 8.0, 14.0);
            let cap = slider(q, h, px, (value - 0.5) * 2.0 * (h.y - 14.0), vec2f(h.x - 1.0, 10.0), lit, color);
            out = cap + out * (1.0 - cap.a);
        }
        default: {}
    }
    // Hide banding in the dark gradients.
    let grain = (hash(in.position.xy) - 0.5) * 0.0007;
    return vec4f(max(out.rgb + vec3f(grain * out.a), vec3f(0.0)), out.a);
}
