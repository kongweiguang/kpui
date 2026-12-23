// Analytic premultiplied-sRGB rounded rectangle and border pipeline.

struct QuadInstance {
    float4 bounds;
    uint2 corner_radii_q2;
    uint2 border_widths_q2;
    uint bg_color_a;
    uint bg_color_b;
    uint border_color;
    uint xform_and_clip;
};

StructuredBuffer<QuadInstance> Instances : register(t0);
cbuffer FrameConstants : register(b0) {
    float2 viewport_size;
    float2 frame_padding;
};

struct QuadVertex {
    float4 position : SV_Position;
    float2 local_px : TEXCOORD0;
    float2 size_px : TEXCOORD1;
    nointerpolation uint2 radii_q2_a : TEXCOORD2;
    nointerpolation uint2 radii_q2_b : TEXCOORD3;
    nointerpolation uint2 borders_q2_a : TEXCOORD4;
    nointerpolation uint bg_a : TEXCOORD5;
    nointerpolation uint bg_b : TEXCOORD6;
    nointerpolation uint border_color : TEXCOORD7;
};

float4 unpack_premul_rgba(uint packed) {
    return float4(
        packed & 255,
        (packed >> 8) & 255,
        (packed >> 16) & 255,
        packed >> 24
    ) / 255.0;
}

QuadVertex vs_main(uint vertex_id : SV_VertexID, uint instance_id : SV_InstanceID) {
    static const float2 corners[6] = {
        float2(0, 0), float2(1, 0), float2(1, 1),
        float2(0, 0), float2(1, 1), float2(0, 1)
    };
    QuadInstance instance = Instances[instance_id];
    float2 uv = corners[vertex_id];
    float2 size = instance.bounds.zw - instance.bounds.xy;
    float2 pixel = instance.bounds.xy + uv * size;
    QuadVertex output;
    output.position = float4(2.0 * pixel.x / viewport_size.x - 1.0,
                             1.0 - 2.0 * pixel.y / viewport_size.y, 0.0, 1.0);
    output.local_px = uv * size;
    output.size_px = size;
    output.radii_q2_a = instance.corner_radii_q2;
    output.radii_q2_b = 0;
    output.borders_q2_a = instance.border_widths_q2;
    output.bg_a = instance.bg_color_a;
    output.bg_b = instance.bg_color_b;
    output.border_color = instance.border_color;
    return output;
}

float rounded_box_sdf(float2 position_px, float2 half_size, float4 corner_radii) {
    uint corner = position_px.y < 0.0 ? (position_px.x < 0.0 ? 0 : 1) : (position_px.x >= 0.0 ? 2 : 3);
    float radius = corner_radii[corner];
    float2 q = abs(position_px) - half_size + radius;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - radius;
}

float4 ps_main(QuadVertex input) : SV_Target0 {
    uint2 radius_words = input.radii_q2_a;
    uint2 border_words = input.borders_q2_a;
    float4 radii = float4(radius_words.x & 65535, radius_words.x >> 16,
                          radius_words.y & 65535, radius_words.y >> 16) * 0.25;
    float4 borders = float4(border_words.x & 65535, border_words.x >> 16,
                            border_words.y & 65535, border_words.y >> 16) * 0.25;
    float2 half_size = input.size_px * 0.5;
    float2 position_px = input.local_px - half_size;
    float outer_distance = rounded_box_sdf(position_px, half_size, radii);
    float outer_coverage = saturate(0.5 - outer_distance);

    float left = borders.w;
    float top = borders.x;
    float right = borders.y;
    float bottom = borders.z;
    float2 inner_half = max(half_size - float2(left + right, top + bottom) * 0.5, 0.0);
    float2 inner_point = position_px - float2((left - right) * 0.5, (top - bottom) * 0.5);
    float4 inner_radii = max(radii - float4(max(left, top), max(top, right),
                                           max(right, bottom), max(bottom, left)), 0.0);
    float inner_distance = rounded_box_sdf(inner_point, inner_half, inner_radii);
    float inner_coverage = saturate(0.5 - inner_distance);
    float4 background = lerp(unpack_premul_rgba(input.bg_a),
                             unpack_premul_rgba(input.bg_b),
                             saturate(input.local_px.y / max(input.size_px.y, 1.0)));
    // Disjoint fill/border coverage keeps rounded corner AA identical to the CPU scalar reference.
    float fill_coverage = min(inner_coverage, outer_coverage);
    float border_coverage = max(outer_coverage - fill_coverage, 0.0);
    return background * fill_coverage + unpack_premul_rgba(input.border_color) * border_coverage;
}
