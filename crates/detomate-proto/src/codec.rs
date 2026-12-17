//! MessagePack encode/decode. Messages are maps with named fields, so older
//! readers skip fields they do not know.

use serde::{Serialize, de::DeserializeOwned};

use crate::PROTO_VERSION;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CodecError {
    #[error("encode failed: {0}")]
    Encode(String),
    #[error("decode failed: {0}")]
    Decode(String),
    #[error("message too large: {len} > {max} bytes")]
    TooLarge { len: usize, max: usize },
    #[error("unsupported protocol version {got} (max supported {max})")]
    Version { got: u8, max: u8 },
}

pub fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>, CodecError> {
    rmp_serde::to_vec_named(msg).map_err(|e| CodecError::Encode(e.to_string()))
}

/// Decode `bytes` as `T`, refusing anything over `max_len` and any message
/// whose `v` is newer than this build understands. Older versions decode
/// (missing fields take their defaults).
pub fn decode<T: DeserializeOwned>(bytes: &[u8], max_len: usize) -> Result<T, CodecError> {
    if bytes.len() > max_len {
        return Err(CodecError::TooLarge {
            len: bytes.len(),
            max: max_len,
        });
    }
    #[derive(serde::Deserialize)]
    struct Head {
        v: u8,
    }
    let head: Head = rmp_serde::from_slice(bytes).map_err(|e| CodecError::Decode(e.to_string()))?;
    if head.v > PROTO_VERSION {
        return Err(CodecError::Version {
            got: head.v,
            max: PROTO_VERSION,
        });
    }
    rmp_serde::from_slice(bytes).map_err(|e| CodecError::Decode(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MAX_INPUT_BYTES, module::*, signals::Signals};

    #[test]
    fn input_roundtrip_with_client_payload() {
        let mut i = ModuleInput::new(Stage::Probe, 1_700_000_000_000, Signals::default());
        i.cli = Some(rmpv::Value::Map(vec![("dt".into(), 12.into())]));
        let b = encode(&i).unwrap();
        assert_eq!(decode::<ModuleInput>(&b, MAX_INPUT_BYTES).unwrap(), i);
    }

    #[test]
    fn newer_version_rejected() {
        let mut o = ModuleOutput::no_opinion(NoOpinion::Neutral);
        o.v = PROTO_VERSION + 1;
        let b = encode(&o).unwrap();
        assert_eq!(
            decode::<ModuleOutput>(&b, 1024),
            Err(CodecError::Version {
                got: PROTO_VERSION + 1,
                max: PROTO_VERSION
            })
        );
    }

    #[test]
    fn unknown_fields_ignored_and_missing_defaulted() {
        // {"v":1,"future":true} decodes as an output with no evidence and no no-opinion
        // (validation, not decoding, rejects that shape).
        let b = rmp_serde::to_vec_named(&serde_json::json!({"v":1,"future":true})).unwrap();
        let o: ModuleOutput = decode(&b, 1024).unwrap();
        assert!(o.ev.is_empty() && o.no.is_none());
    }

    #[test]
    fn oversize_rejected_before_parsing() {
        assert_eq!(
            decode::<ModuleOutput>(&[0u8; 10], 5),
            Err(CodecError::TooLarge { len: 10, max: 5 })
        );
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        assert!(matches!(
            decode::<ModuleOutput>(&[0xc1, 0xff], 1024),
            Err(CodecError::Decode(_))
        ));
    }
}
