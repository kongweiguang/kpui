// @author kongweiguang
// Premultiplied RGBA8 sprites with structured xform_data and clip lookups.

struct SpriteInstance {
    float4 bounds;
    float4 atlas_uv;
    uint tint;
    uint asset_page_and_flags;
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

StructuredBuffer<SpriteInstance> Instances : register(t0);
StructuredBuffer<TransformRecord> VertexTransforms : register(t1);
StructuredBuffer<ClipRecord> Clips : register(t2);
StructuredBuffer<TransformRecord> PixelTransforms : register(t3);
Texture2D<float4> SpriteAtlas : register(t4);
cbuffer FrameConstants : register(b0) {
    float2 viewport_size;
    float2 frame_padding;
};

struct SpriteVertex {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    nointerpolation uint tint : TEXCOORD1;
    nointerpolation uint transform_index : TEXCOORD2;
    nointerpolation uint xform_and_clip : TEXCOORD3;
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

SpriteVertex vs_main(uint vertex_id : SV_VertexID, uint instance_id : SV_InstanceID) {
    static const float2 corners[6] = {
        float2(0, 0), float2(1, 0), float2(1, 1),
        float2(0, 0), float2(1, 1), float2(0, 1)
    };
    SpriteInstance instance = Instances[instance_id];
    uint transform_index = instance.xform_and_clip & 0xffff;
    TransformRecord xform_data = VertexTransforms[transform_index];
    float2 uv = corners[vertex_id];
    float2 local = lerp(instance.bounds.xy, instance.bounds.zw, uv);
    float2 pixel = world_from_local(local, xform_data);
    SpriteVertex output;
    output.position = float4(2.0 * pixel.x / viewport_size.x - 1.0,
                             1.0 - 2.0 * pixel.y / viewport_size.y, 0.0, 1.0);
    output.uv = lerp(instance.atlas_uv.xy, instance.atlas_uv.zw, uv);
    output.tint = instance.tint;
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

float4 ps_main(SpriteVertex input) : SV_Target0 {
    uint atlas_width;
    uint atlas_height;
    SpriteAtlas.GetDimensions(atlas_width, atlas_height);
    int2 pixel = int2(input.uv * float2(atlas_width, atlas_height));
    pixel = clamp(pixel, int2(0, 0), int2(atlas_width - 1, atlas_height - 1));
    float4 sampled = SpriteAtlas.Load(int3(pixel, 0));
    float4 tint = unpack_premul_rgba(input.tint);
    float4 output = sampled * tint * clip_coverage(input.xform_and_clip, input.position.xy);
    output.rgb = min(output.rgb, output.aaa);
    return output;
}
