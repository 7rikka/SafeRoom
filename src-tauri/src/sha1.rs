//! 一个够用的 SHA-1，用来给 VPK 内容算「身份指纹」。
//!
//! 用途是**识别**而不是防篡改：文件名会变（`_v1` 后缀、用户改名），addoninfo 里的
//! 版本号作者又常常不写，只有内容哈希能确定「两个文件是不是同一个东西」。
//! 这种场景下 sha1 完全够用，也不必为了它换掉 `meta.json` 里已经存下的几十万条缓存。
//!
//! 注意：**不要拿它做安全校验**。安装包下载走的是 sha256（见 `update.rs`）——
//! sha1 已经有可行的碰撞构造，挡不住「有人把内容换掉」。
//!
//! 不引第三方 crate 是不想为 60 行代码多一个依赖（也省一次「离线装不上」的坑）。
//! 只实现「一次性喂完再取十六进制」，没有 hmac / streaming 之类的扩展。

pub struct Sha1 {
    state: [u32; 5],
    length: u64,
    buffer: Vec<u8>,
}

impl Sha1 {
    pub fn new() -> Self {
        Self {
            state: [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0],
            length: 0,
            buffer: Vec::with_capacity(64),
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.length += data.len() as u64;
        self.buffer.extend_from_slice(data);
        let mut offset = 0;
        while self.buffer.len() - offset >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&self.buffer[offset..offset + 64]);
            self.compress(&block);
            offset += 64;
        }
        if offset > 0 {
            self.buffer.drain(..offset);
        }
    }

    pub fn finish_hex(mut self) -> String {
        let bit_len = self.length * 8;
        let mut tail = std::mem::take(&mut self.buffer);
        tail.push(0x80);
        while tail.len() % 64 != 56 {
            tail.push(0);
        }
        tail.extend_from_slice(&bit_len.to_be_bytes());
        for chunk in tail.chunks(64) {
            let mut block = [0u8; 64];
            block.copy_from_slice(chunk);
            self.compress(&block);
        }
        self.state
            .iter()
            .map(|word| format!("{word:08x}"))
            .collect::<String>()
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let [mut a, mut b, mut c, mut d, mut e] = self.state;
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
    }
}

impl Default for Sha1 {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha1_of(text: &str) -> String {
        let mut hasher = Sha1::new();
        hasher.update(text.as_bytes());
        hasher.finish_hex()
    }

    #[test]
    fn matches_known_vectors() {
        assert_eq!(sha1_of(""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(sha1_of("abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        // 跨块（> 64 字节）也要对，走的是 compress 的循环分支
        assert_eq!(
            sha1_of("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }
}
