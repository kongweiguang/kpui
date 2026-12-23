// @author kongweiguang
// Analytic rounded rectangles with structured xform_data and clip lookups.

struct QuadInstance {
    float4 bounds;
    uint2 corner_radii_q2;
    uint2 border_widths_q2;
    uint bg_color_a;
    uint bg_color_b;
    uint border_color;
    uint xform_and_clip;
};

struct TransformRecord {
    float4 world_x;
    float4 world_y;
    float4 local_x;
    float4 local_y;
};

struct ClipRecord {
    float4 bounds;
    float4 radii;
    uint transform_index;
    uint parent_index;
    uint flags;
    uint reserved;
};

StructuredBuffer<QuadInstance> Instances : register(t0);
StructuredBuffer<TransformRecord> VertexTransforms : register(t1);
StructuredBuffer<ClipRecord> Clips : register(t2);
StructuredBuffer<TransformRecord> PixelTransforms : register(t3);
cbuffer FrameConstants : register(b0) {
    float2 viewport_size;
    float2 frame_padding;
};

struct QuadVertex {
    float4 position : SV_Position;
    nointerpolation float4 bounds : TEXCOORD0;
    nointerpolation uint transform_index : TEXCOORD1;
    nointerpolation uint xform_and_clip : TEXCOORD2;
    nointerpolation uint2 radii_q2_a : TEXCOORD3;
    nointerpolation uint2 borders_q2_a : TEXCOORD4;
    nointerpolation uint bg_a : TEXCOORD5;
    nointerpolation uint bg_b : TEXCOORD6;
    nointerpolation uint border_color : TEXCOORD7;
};

float2 world_from_local(float2 position_xy, TransformRecord xform_data) {
    float3 local = float3(position_xy, 1.0);
    return float2(dot(xform_data.world_x.xyz, local), dot(xform_data.world_y.xyz, local));
}

float2 local_from_world(float2 position_xy, TransformRecord xform_data) {
    float3 world = float3(position_xy, 1.0);
    return float2(dot(xform_data.local_x.xyz, world), dot(xform_data.local_y.xyz, world));
}

float4 unpack_premul_rgba(uint packed) {
    return float4(packed & 255, (packed >> 8) & 255,
                  (packed >> 16) & 255, packed >> 24) / 255.0;
}

QuadVertex vs_main(uint vertex_id : SV_VertexID, uint instance_id : SV_InstanceID) {
    static const float2 corners[6] = {
        float2(0, 0), float2(1, 0), float2(1, 1),
        float2(0, 0), float2(1, 1), float2(0, 1)
    };
    QuadInstance instance = Instances[instance_id];
    uint transform_index = instance.xform_and_clip & 0xffff;
    TransformRecord xform_data = VertexTransforms[transform_index];
    float2 local = instance.bounds.xy + instance.bounds.zw * corners[vertex_id];
    float2 pixel = world_from_local(local, xform_data) + (corners[vertex_id] * 2.0 - 1.0);
    QuadVertex output;
    output.position = float4(2.0 * pixel.x / viewport_size.x - 1.0,
                             1.0 - 2.0 * pixel.y / viewport_size.y, 0.0, 1.0);
    output.bounds = instance.bounds;
    output.transform_index = transform_index;
    output.xform_and_clip = instance.xform_and_clip;
    output.radii_q2_a = instance.corner_radii_q2;
    output.borders_q2_a = instance.border_widths_q2;
    output.bg_a = instance.bg_color_a;
    output.bg_b = instance.bg_color_b;
    output.border_color = instance.border_color;
    return output;
}

float rounded_distance(float4 bounds, float4 radii, float2 position_xy, out float2 gradient) {
    float2 center = bounds.xy + bounds.zw * 0.5;
    uint corner = position_xy.y < center.y ? (position_xy.x < center.x ? 0 : 1)
                                    : (position_xy.x >= center.x ? 2 : 3);
    float radius = clamp(radii[corner], 0.0, min(bounds.z, bounds.w) * 0.5);
    float2 q = abs(position_xy - center) - (bounds.zw * 0.5 - radius);
    float2 outside = max(q, 0.0);
    float outside_length = length(outside);
    float inside = min(max(q.x, q.y), 0.0);
    float distance = outside_length + inside - radius;
    float2 signs = float2(position_xy.x < center.x ? -1.0 : 1.0,
                          position_xy.y < center.y ? -1.0 : 1.0);
    if (outside_length > 0.0) {
        gradient = signs * outside / outside_length;
    } else if (q.x > q.y) {
        gradient = float2(signs.x, 0.0);
    } else {
        gradient = float2(0.0, signs.y);
    }
    return distance;
}

float transformed_coverage(float4 bounds, float4 radii, float2 world_point,
                           TransformRecord xform_data) {
    float2 local_point = local_from_world(world_point, xform_data);
    float2 local_gradient;
    float distance = rounded_distance(bounds, radii, local_point, local_gradient);
    float2 world_gradient = float2(
        xform_data.local_x.x * local_gradient.x + xform_data.local_y.x * local_gradient.y,
        xform_data.local_x.y * local_gradient.x + xform_data.local_y.y * local_gradient.y);
    float derivative = length(world_gradient);
    return derivative > 0.0 ? saturate(0.5 - distance / derivative) : 0.0;
}

float clip_coverage(uint packed_clip, float2 world_point) {
    uint clip_count;
    uint clip_stride;
    Clips.GetDimensions(clip_count, clip_stride);
    uint current = ((packed_clip >> 16) & 0x3fff) + 1;
    float coverage = 1.0;
    [loop]
    for (uint depth = 0; depth < clip_count && current < clip_count; ++depth) {
        ClipRecord clip = Clips[current];
        if ((clip.flags & 1) == 0) {
            TransformRecord xform_data = PixelTransforms[clip.transform_index];
            coverage *= transformed_coverage(clip.bounds, clip.radii, world_point, xform_data);
            if (coverage <= 0.0) {
                return 0.0;
            }
        }
        current = clip.parent_index;
    }
    return coverage;
}

float4 ps_main(QuadVertex input) : SV_Target0 {
    uint2 radius_words = input.radii_q2_a;
    uint2 border_words = input.borders_q2_a;
    float4 radii = float4(radius_words.x & 65535, radius_words.x >> 16,
                          radius_words.y & 65535, radius_words.y >> 16) * 0.25;
    float4 borders = float4(border_words.x & 65535, border_words.x >> 16,
                            border_words.y & 65535, border_words.y >> 16) * 0.25;
    TransformRecord xform_data = PixelTransforms[input.transform_index];
    float2 local = local_from_world(input.position.xy, xform_data);
    float2 size = input.bounds.zw;
    float4 outer_bounds = float4(input.bounds.xy, size);
    float4 inner_bounds = float4(
        input.bounds.xy + float2(borders.w, borders.x),
        max(size - float2(borders.w + borders.y, borders.x + borders.z), 0.0));
    float4 inner_radii = max(radii - float4(max(borders.x, borders.w),
                                            max(borders.x, borders.y),
                                            max(borders.z, borders.y),
                                            max(borders.z, borders.w)), 0.0);
    float clip_mask = clip_coverage(input.xform_and_clip, input.position.xy);
    float outer = transformed_coverage(outer_bounds, radii, input.position.xy, xform_data) * clip_mask;
    float inner = min(
        transformed_coverage(inner_bounds, inner_radii, input.position.xy, xform_data) * clip_mask,
        outer);
    float fill = min(inner, outer);
    float border = max(outer - fill, 0.0);
    float gradient = saturate((local.y - input.bounds.y) / max(size.y, 1.0));
    float4 background = lerp(unpack_premul_rgba(input.bg_a),
                             unpack_premul_rgba(input.bg_b), gradient);
    return background * fill + unpack_premul_rgba(input.border_color) * border;
}
