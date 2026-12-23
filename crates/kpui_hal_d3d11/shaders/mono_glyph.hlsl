// @author kongweiguang
// Grayscale R8 and opaque ClearType glyph pipelines with structured transforms and clips.

struct GlyphInstance {
    float2 pos;
    uint size_q16;
    uint atlas_uv_q16;
    uint color;
    uint atlas_page_and_flags;
    uint xform_and_clip;
    uint reserved;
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

StructuredBuffer<GlyphInstance> Instances : register(t0);
StructuredBuffer<TransformRecord> VertexTransforms : register(t1);
Texture2D<float> GlyphAtlas : register(t4);
StructuredBuffer<ClipRecord> Clips : register(t2);
StructuredBuffer<TransformRecord> PixelTransforms : register(t3);
cbuffer FrameConstants : register(b0) {
    float2 viewport_size;
    float2 frame_padding;
};

struct GlyphVertex {
    float4 position : SV_Position;
    nointerpolation float2 origin_px : TEXCOORD0;
    nointerpolation uint2 size_px : TEXCOORD1;
    nointerpolation uint2 atlas_uv : TEXCOORD2;
    nointerpolation uint color : TEXCOORD3;
    nointerpolation uint transform_index : TEXCOORD4;
    nointerpolation uint xform_and_clip : TEXCOORD5;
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

GlyphVertex vs_main(uint vertex_id : SV_VertexID, uint instance_id : SV_InstanceID) {
    static const float2 corners[6] = {
        float2(0, 0), float2(1, 0), float2(1, 1),
        float2(0, 0), float2(1, 1), float2(0, 1)
    };
    GlyphInstance instance = Instances[instance_id];
    uint transform_index = instance.xform_and_clip & 0xffff;
    TransformRecord xform_data = VertexTransforms[transform_index];
    uint2 packed_size = uint2(instance.size_q16 & 65535, instance.size_q16 >> 16);
    uint2 packed_uv = uint2(instance.atlas_uv_q16 & 65535, instance.atlas_uv_q16 >> 16);
    float2 size = float2(packed_size);
    float2 local = instance.pos + corners[vertex_id] * size;
    float2 pixel = world_from_local(local, xform_data);
    GlyphVertex output;
    output.position = float4(2.0 * pixel.x / viewport_size.x - 1.0,
                             1.0 - 2.0 * pixel.y / viewport_size.y, 0.0, 1.0);
    output.origin_px = instance.pos;
    output.size_px = packed_size;
    output.atlas_uv = packed_uv;
    output.color = instance.color;
    output.transform_index = transform_index;
    output.xform_and_clip = instance.xform_and_clip;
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
    float distance = outside_length + min(max(q.x, q.y), 0.0) - radius;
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

uint stem_contrast_adjust(uint coverage, uint foreground_luma) {
    float c = float(coverage) / 255.0;
    float distance = abs(2.0 * float(foreground_luma) / 255.0 - 1.0);
    float delta = c * (1.0 - c) * (2.0 * c - 1.0) * distance * 0.25;
    float adjusted = float(coverage) + (delta < 0.0 ? -floor(-delta * 255.0 + 0.5)
                                                    : floor(delta * 255.0 + 0.5));
    return uint(clamp(adjusted, 0.0, 255.0));
}

float4 ps_main(GlyphVertex input) : SV_Target0 {
    TransformRecord xform_data = PixelTransforms[input.transform_index];
    float2 local = local_from_world(input.position.xy, xform_data) - input.origin_px;
    if (any(local < 0.0) || any(local >= float2(input.size_px))) {
        return 0.0;
    }
    int2 pixel = int2(input.atlas_uv + uint2(local));
    uint coverage = uint(round(saturate(GlyphAtlas.Load(int3(pixel, 0))) * 255.0));
    float4 foreground = unpack_premul_rgba(input.color);
    uint luma = uint(round(dot(foreground.rgb / max(foreground.a, 0.00001),
                               float3(77.0, 150.0, 29.0) / 256.0) * 255.0));
    float cov = float(stem_contrast_adjust(coverage, luma)) / 255.0;
    cov *= clip_coverage(input.xform_and_clip, input.position.xy);
    return float4(foreground.rgb * cov, foreground.a * cov);
}

struct ClearTypeOutput {
    float4 color : SV_Target0;
    float4 coverage : SV_Target1;
};

ClearTypeOutput ps_cleartype(GlyphVertex input) {
    TransformRecord xform_data = PixelTransforms[input.transform_index];
    float2 local = local_from_world(input.position.xy, xform_data) - input.origin_px;
    int2 pixel = int2(input.atlas_uv.x + uint(local.x) * 3,
                      input.atlas_uv.y + uint(local.y));
    float red = GlyphAtlas.Load(int3(pixel, 0));
    float green = GlyphAtlas.Load(int3(pixel + int2(1, 0), 0));
    float blue = GlyphAtlas.Load(int3(pixel + int2(2, 0), 0));
    float4 foreground = unpack_premul_rgba(input.color);
    ClearTypeOutput output;
    output.color = float4(foreground.rgb, 1.0);
    output.coverage = float4(red, green, blue, 1.0);
    return output;
}
