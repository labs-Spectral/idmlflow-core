use crate::EngineError;
use std::io;

/// Writers stop before retaining bytes in excess of the caller's remaining limit.
pub(crate) struct Output {
    cursor: io::Cursor<Vec<u8>>,
    limit: u64,
    exceeded: bool,
}
impl Output {
    pub(crate) fn new(limit: u64) -> Self {
        Self {
            cursor: io::Cursor::new(Vec::new()),
            limit,
            exceeded: false,
        }
    }
    pub(crate) fn finish(self) -> Vec<u8> {
        self.cursor.into_inner()
    }
    pub(crate) fn result<T>(
        &self,
        result: Result<T, impl std::fmt::Display>,
    ) -> Result<T, EngineError> {
        self.result_for(result, "style_serialization", "styles")
    }
    pub(crate) fn result_for<T>(
        &self,
        result: Result<T, impl std::fmt::Display>,
        code: &str,
        phase: &str,
    ) -> Result<T, EngineError> {
        result.map_err(|error| {
            if self.exceeded {
                EngineError::limit(if phase == "styles" {
                    "Style artifact set"
                } else {
                    "Modify artifact set"
                })
            } else {
                EngineError::new(code, phase, error.to_string())
            }
        })
    }
}
impl io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.limit.saturating_sub(self.cursor.position()) {
            self.exceeded = true;
            return Err(io::Error::other("Artifact set exceeds byte limit"));
        }
        self.cursor.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl io::Seek for Output {
    fn seek(&mut self, position: io::SeekFrom) -> io::Result<u64> {
        self.cursor.seek(position)
    }
}
