const MAX_STOPS: u32 = 32u;

struct Globals {
  viewport: vec4<f32>,
  stop_colors: array<vec4<f32>, 32>,
  stop_positions: array<vec4<f32>, 32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var atlas_sampler: sampler;
@group(0) @binding(2) var atlas_texture: texture_2d<f32>;

struct Instance {
  @location(0) center_half: vec4<f32>,
  @location(1) quad_rot: vec4<f32>,
  @location(2) radii: vec4<f32>,
  @location(3) color0: vec4<f32>,
  @location(4) color1: vec4<f32>,
  @location(5) grad: vec4<f32>,
  @location(6) params: vec4<f32>,
  @location(7) extra: vec4<f32>,
  @location(8) uv: vec4<f32>,
};

struct VsOut {
  @builtin(position) position: vec4<f32>,
  @location(0) local_pos: vec2<f32>,
  @location(1) @interpolate(flat) half: vec2<f32>,
  @location(2) @interpolate(flat) uv_rect: vec4<f32>,
  @location(3) @interpolate(flat) radii: vec4<f32>,
  @location(4) @interpolate(flat) color0: vec4<f32>,
  @location(5) @interpolate(flat) color1: vec4<f32>,
  @location(6) @interpolate(flat) grad: vec4<f32>,
  @location(7) @interpolate(flat) params: vec4<f32>,
  @location(8) @interpolate(flat) extra: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32, inst: Instance) -> VsOut {
  var corners = array<vec2<f32>, 6>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(1.0, -1.0),
    vec2<f32>(-1.0, 1.0),
    vec2<f32>(-1.0, 1.0),
    vec2<f32>(1.0, -1.0),
    vec2<f32>(1.0, 1.0),
  );
  let corner = corners[vertex_index];
  let quad_half = inst.quad_rot.xy;
  let rot = inst.quad_rot.zw;
  let local = corner * quad_half;
  let rotated = vec2<f32>(
    local.x * rot.x - local.y * rot.y,
    local.x * rot.y + local.y * rot.x,
  );
  let device = inst.center_half.xy + rotated;
  let ndc_x = device.x / globals.viewport.x * 2.0 - 1.0;
  let ndc_y = 1.0 - device.y / globals.viewport.y * 2.0;
  var out: VsOut;
  out.position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
  out.local_pos = local;
  out.half = inst.center_half.zw;
  out.uv_rect = inst.uv;
  out.radii = inst.radii;
  out.color0 = inst.color0;
  out.color1 = inst.color1;
  out.grad = inst.grad;
  out.params = inst.params;
  out.extra = inst.extra;
  return out;
}

fn gradient_color(start: i32, count: i32, t: f32) -> vec4<f32> {
  if count <= 0 {
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
  }
  let start_u = u32(start);
  var previous = globals.stop_colors[start_u];
  if count == 1 {
    return previous;
  }
  var previous_t = globals.stop_positions[start_u].x;
  if t <= previous_t {
    return previous;
  }
  for (var i: i32 = 1; i < count; i = i + 1) {
    let index = u32(start + i);
    let position = globals.stop_positions[index].x;
    let next = globals.stop_colors[index];
    if t <= position {
      let span = max(position - previous_t, 0.00001);
      let factor = clamp((t - previous_t) / span, 0.0, 1.0);
      return mix(previous, next, factor);
    }
    previous_t = position;
    previous = next;
  }
  return previous;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let shape_kind = i32(round(in.params.x));
  let paint_kind = i32(round(in.params.y));
  let opacity = in.params.z;
  let grad_start = i32(round(in.params.w));
  let grad_count = i32(round(in.extra.x));
  let stroke_half = in.extra.y;
  let stroke_offset = in.extra.z;
  let option = i32(round(in.extra.w));

  var coverage = 1.0;
  if shape_kind == 2 {
    let norm = in.local_pos / max(in.half * 2.0, vec2<f32>(0.0001)) + vec2<f32>(0.5);
    let uv = in.uv_rect.xy + norm * in.uv_rect.zw;
    let tex = textureSample(atlas_texture, atlas_sampler, uv);
    coverage = tex.a;
  } else {
    var distance = 0.0;
    if shape_kind == 0 {
      let p = in.local_pos;
      let h = max(in.half, vec2<f32>(0.0));
      var radius = in.radii.x;
      if p.x >= 0.0 && p.y < 0.0 {
        radius = in.radii.y;
      } else if p.x >= 0.0 && p.y >= 0.0 {
        radius = in.radii.z;
      } else if p.x < 0.0 && p.y >= 0.0 {
        radius = in.radii.w;
      }
      radius = clamp(radius, 0.0, min(h.x, h.y));
      let q = abs(p) - h + vec2<f32>(radius);
      distance = min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - radius;
    } else if shape_kind == 1 {
      let p = in.local_pos;
      let h = max(in.half, vec2<f32>(0.0001));
      let k0 = length(p / h);
      let k1 = length(p / (h * h));
      distance = k0 * (k0 - 1.0) / max(k1, 0.00001);
    } else if shape_kind == 3 {
      let a = in.grad.xy;
      let b = in.grad.zw;
      let ab = b - a;
      let len = max(length(ab), 0.00001);
      let direction = ab / len;
      let rel = in.local_pos - a;
      let along = dot(rel, direction);
      let perpendicular = abs(rel.x * direction.y - rel.y * direction.x);
      let half_len = len * 0.5;
      let w = max(stroke_half, 0.01);
      if option == 0 {
        distance = max(abs(along - half_len) - half_len, perpendicular - w);
      } else if option == 2 {
        distance = max(abs(along - half_len) - (half_len + w), perpendicular - w);
      } else {
        let t = clamp(along / len, 0.0, 1.0);
        distance = length(rel - ab * t) - w;
      }
    }
    if shape_kind != 3 && stroke_half > 0.0 {
      distance = abs(distance + stroke_offset) - stroke_half;
    }
    coverage = clamp(0.5 - distance, 0.0, 1.0);
  }

  if coverage <= 0.0 || opacity <= 0.0 {
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
  }

  var color = in.color0;
  if shape_kind != 2 && paint_kind == 3 {
    let norm = in.local_pos / max(in.half * 2.0, vec2<f32>(0.0001)) + vec2<f32>(0.5);
    let uv = in.uv_rect.xy + norm * in.uv_rect.zw;
    let sampled = textureSample(atlas_texture, atlas_sampler, uv);
    if option == 1 && (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
      color = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    } else {
      color = sampled;
    }
  } else if shape_kind != 2 && paint_kind == 1 {
    let delta = in.grad.zw;
    let denominator = max(dot(delta, delta), 0.000001);
    let t = clamp(dot(in.local_pos - in.grad.xy, delta) / denominator, 0.0, 1.0);
    color = gradient_color(grad_start, grad_count, t);
  } else if shape_kind != 2 && paint_kind == 2 {
    let center = in.grad.xy;
    let radius = max(in.grad.z, 0.000001);
    let t = clamp(length(in.local_pos - center) / radius, 0.0, 1.0);
    color = gradient_color(grad_start, grad_count, t);
  }

  let out_alpha = clamp(color.a * opacity * coverage, 0.0, 1.0);
  if out_alpha <= 0.0 {
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
  }
  return vec4<f32>(color.rgb, out_alpha);
}
