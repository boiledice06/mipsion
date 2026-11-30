use super::{Error, REQUEST_BYTES, SOURCE_BYTES};
use serde::de::DeserializeOwned;
use serde_json::Value;
/// Tauri already parsed InvokeBody before this boundary; its allocations are
/// explicitly outside the post-parse application admission bound.
pub fn request<T: DeserializeOwned>(value: &Value, limit: usize) -> Result<T, Error> {
    fn shape(value: &Value, depth: usize, nodes: &mut usize) -> Result<(), Error> {
        *nodes += 1;
        if depth > 32 || *nodes > 131_072 {
            return Err(Error::ResourceLimit);
        }
        match value {
            Value::Array(a) => {
                if a.len() > 4096 {
                    return Err(Error::ResourceLimit);
                }
                for v in a {
                    shape(v, depth + 1, nodes)?;
                }
            }
            Value::Object(o) => {
                if o.len() > 64 {
                    return Err(Error::ResourceLimit);
                }
                for (k, v) in o {
                    if k.len() > 128 {
                        return Err(Error::InvalidSchema);
                    }
                    shape(v, depth + 1, nodes)?;
                }
            }
            Value::String(s) => {
                if s.len() > SOURCE_BYTES {
                    return Err(Error::ResourceLimit);
                }
            }
            _ => {}
        }
        Ok(())
    }
    struct Count {
        size: usize,
        limit: usize,
    }
    impl std::io::Write for Count {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.size = self
                .size
                .checked_add(b.len())
                .ok_or(std::io::ErrorKind::FileTooLarge)?;
            if self.size > self.limit {
                return Err(std::io::ErrorKind::FileTooLarge.into());
            }
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    shape(value, 0, &mut 0)?;
    serde_json::to_writer(
        &mut Count {
            size: 0,
            limit: limit.min(REQUEST_BYTES),
        },
        value,
    )
    .map_err(|_| Error::ResourceLimit)?;
    T::deserialize(value).map_err(|_| Error::InvalidSchema)
}
