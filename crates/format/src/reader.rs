use std::io::{self, Read};

pub type Res<T> = Result<T, String>;

#[derive(Clone)]
pub struct Reader<'a> {
    pub b: &'a [u8],
    pub p: usize,
}

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b, p: 0 }
    }
    pub fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let e = self
            .p
            .checked_add(n)
            .filter(|e| *e <= self.b.len())
            .ok_or_else(|| format!("unexpected end of data at {}", self.p))?;
        let s = &self.b[self.p..e];
        self.p = e;
        Ok(s)
    }
    pub fn u8(&mut self) -> Res<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Res<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Res<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn i32(&mut self) -> Res<i32> {
        Ok(self.u32()? as i32)
    }
    pub fn u64(&mut self) -> Res<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn f32(&mut self) -> Res<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    pub fn f64(&mut self) -> Res<f64> {
        Ok(f64::from_bits(self.u64()?))
    }
    /// Length-prefixed UTF-8, with optional NUL padding.
    pub fn string(&mut self) -> Res<String> {
        let n = self.u32()? as usize;
        let s = self.take(n)?;
        let e = s.iter().position(|c| *c == 0).unwrap_or(n);
        Ok(String::from_utf8_lossy(&s[..e]).into_owned())
    }
    pub fn pad4(&mut self, n: usize) -> Res<()> {
        self.take((4 - n % 4) % 4).map(|_| ())
    }
}

pub fn unzstd(b: &[u8], expect: usize) -> Res<Vec<u8>> {
    let mut out = Vec::with_capacity(expect);
    let err = |e: &dyn std::fmt::Display| format!("zstd: {e}");
    let mut d = ruzstd::decoding::StreamingDecoder::new(b).map_err(|e| err(&e))?;
    Read::by_ref(&mut d).take(expect as u64).read_to_end(&mut out).map_err(|e: io::Error| err(&e))?;
    if out.len() != expect {
        return Err(format!("zstd: got {} bytes, expected {expect}", out.len()));
    }
    Ok(out)
}
