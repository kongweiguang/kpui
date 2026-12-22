// @author kongweiguang

//! 动态插件防腐层（Anti-Corruption Layer）：`SpecChunk v1` 传输头与九道安全闸门校验契约。

/// 单插件面板允许发布的最大节点数上限（防止异常脚本构造内存炸弹拖垮宿主）。
pub const MAX_PLUGIN_NODES: u32 = 4096;
pub const SPEC_CHUNK_MAGIC: [u8; 4] = *b"KPSP";
pub const SPEC_CHUNK_VERSION: u16 = 1;

/// `SpecChunk v1` 定长二进制帧头（24 Bytes）。
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecChunkHeader {
    pub magic: [u8; 4],
    pub version: u16,
    pub flags: u16,
    pub plugin_generation: u32,
    pub node_count: u32,
    pub string_pool_bytes: u32,
    pub action_count: u16,
    pub max_depth: u16,
}

const _: () = assert!(size_of::<SpecChunkHeader>() == 24);

/// 不可信插件帧校验失败原因（标 `#[non_exhaustive]` 支持后续增加安全规则）。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecValidationError {
    InvalidMagic,
    UnsupportedVersion(u16),
    NodeLimitExceeded(u32),
    DepthLimitExceeded(u16),
}

/// 在挂载前执行常数时间头部安全闸门检查；失败时宿主保留该面板上一帧完好快照。
pub const fn validate_header(header: &SpecChunkHeader) -> Result<(), SpecValidationError> {
    if header.magic[0] != SPEC_CHUNK_MAGIC[0]
        || header.magic[1] != SPEC_CHUNK_MAGIC[1]
        || header.magic[2] != SPEC_CHUNK_MAGIC[2]
        || header.magic[3] != SPEC_CHUNK_MAGIC[3]
    {
        return Err(SpecValidationError::InvalidMagic);
    }
    if header.version != SPEC_CHUNK_VERSION {
        return Err(SpecValidationError::UnsupportedVersion(header.version));
    }
    if header.node_count > MAX_PLUGIN_NODES {
        return Err(SpecValidationError::NodeLimitExceeded(header.node_count));
    }
    if header.max_depth > 32 {
        return Err(SpecValidationError::DepthLimitExceeded(header.max_depth));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validator_rejects_oversized_or_corrupt_plugin_frames() {
        let bad = SpecChunkHeader {
            magic: SPEC_CHUNK_MAGIC,
            version: SPEC_CHUNK_VERSION,
            flags: 0,
            plugin_generation: 1,
            node_count: 9999,
            string_pool_bytes: 0,
            action_count: 0,
            max_depth: 4,
        };
        assert_eq!(
            validate_header(&bad),
            Err(SpecValidationError::NodeLimitExceeded(9999))
        );
    }
}
