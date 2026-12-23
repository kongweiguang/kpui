// Premultiplied RGBA8 color sprite sampling with premultiplied tint.

struct SpriteInstance {
    float4 bounds;
    float4 atlas_uv;
    uint tint;
    uint asset_page_and_flags;
    uint xform_and_clip;
    uint reserved;
};

StructuredBuffer<SpriteInstance> Instances : register(t0);
Texture2D<float4> SpriteAtlas : register(t1);
cbuffer FrameConstants : register(b0) {
    float2 viewport_size;
    float2 frame_padding;
};

struct SpriteVertex {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    nointerpolation uint tint : TEXCOORD1;
};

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
    float2 uv = corners[vertex_id];
    float2 pixel = instance.bounds.xy + uv * (instance.bounds.zw - instance.bounds.xy);
    SpriteVertex output;
    output.position = float4(2.0 * pixel.x / viewport_size.x - 1.0,
                             1.0 - 2.0 * pixel.y / viewport_size.y, 0.0, 1.0);
    output.uv = lerp(instance.atlas_uv.xy, instance.atlas_uv.zw, uv);
    output.tint = instance.tint;
    return output;
}

float4 ps_main(SpriteVertex input) : SV_Target0 {
    uint atlas_width;
    uint atlas_height;
    SpriteAtlas.GetDimensions(atlas_width, atlas_height);
    int2 pixel = int2(input.uv * float2(atlas_width, atlas_height));
    pixel = clamp(pixel, int2(0, 0), int2(atlas_width - 1, atlas_height - 1));
    float4 sampled = SpriteAtlas.Load(int3(pixel, 0));
    float4 tint = unpack_premul_rgba(input.tint);
    float4 output = sampled * tint;
    output.rgb = min(output.rgb, output.aaa);
    return output;
}
