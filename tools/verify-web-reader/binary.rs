pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            let j = i * 4;
            *word = u32::from_be_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let mut a = h0;
        let mut b = h1;
        let mut c = h2;
        let mut d = h3;
        let mut e = h4;

        for i in 0..80 {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(w[i]);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

const B64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(B64_ALPHABET[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHABET[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHABET[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn b64_value(b: u8) -> Option<u32> {
    match b {
        b'A'..=b'Z' => Some((b - b'A') as u32),
        b'a'..=b'z' => Some((b - b'a') as u32 + 26),
        b'0'..=b'9' => Some((b - b'0') as u32 + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

pub fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let raw: Vec<u8> = text
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();

    let mut data_len = raw.len();
    let mut pad = 0usize;
    while data_len > 0 && raw[data_len - 1] == b'=' {
        data_len -= 1;
        pad += 1;
        if pad > 2 {
            return Err("invalid base64 padding".to_string());
        }
    }
    if raw[..data_len].contains(&b'=') {
        return Err("invalid base64 padding".to_string());
    }
    let data = &raw[..data_len];

    if pad > 0 {
        if raw.len() % 4 != 0 {
            return Err("invalid base64 length".to_string());
        }
        let rem = data.len() % 4;
        let expected_pad = if rem == 0 { 0 } else { 4 - rem };
        if expected_pad != pad {
            return Err("invalid base64 padding".to_string());
        }
    }
    if data.len() % 4 == 1 {
        return Err("invalid base64 length".to_string());
    }

    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for &ch in data {
        let v = b64_value(ch)
            .ok_or_else(|| format!("invalid base64 character: 0x{ch:02x}"))?;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

fn crc32_update(mut c: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        let idx = ((c ^ b as u32) & 0xFF) as usize;
        c = CRC32_TABLE[idx] ^ (c >> 8);
    }
    c
}

pub fn crc32(data: &[u8]) -> u32 {
    crc32_update(0xFFFF_FFFF, data) ^ 0xFFFF_FFFF
}

pub fn adler32(data: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a += byte as u32;
        if a >= 65521 {
            a -= 65521;
        }
        b += a;
        if b >= 65521 {
            b -= 65521;
        }
    }
    (b << 16) | a
}

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const PNG_1X1_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

pub fn png_1x1() -> Vec<u8> {
    base64_decode(PNG_1X1_BASE64).expect("embedded 1x1 PNG fixture is valid base64")
}

fn push_png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let c = crc32_update(crc32_update(0xFFFF_FFFF, kind), data) ^ 0xFFFF_FFFF;
    out.extend_from_slice(&c.to_be_bytes());
}

fn next_noise(state: &mut u64) -> u8 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 56) as u8
}

pub fn tall_png(width: usize, height: usize) -> Vec<u8> {
    let row_bytes = width * 3 + 1;
    let total_raw = row_bytes * height;
    let block_count = if total_raw == 0 {
        1
    } else {
        total_raw.div_ceil(65535)
    };
    let zlib_len = 2 + total_raw + block_count * 5 + 4;
    let capacity = PNG_SIGNATURE.len() + 25 + 12 + zlib_len + 12;

    let mut out = Vec::with_capacity(capacity);
    out.extend_from_slice(&PNG_SIGNATURE);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&(width as u32).to_be_bytes());
    ihdr[4..8].copy_from_slice(&(height as u32).to_be_bytes());
    ihdr[8] = 8;
    ihdr[9] = 2;
    push_png_chunk(&mut out, b"IHDR", &ihdr);

    let idat_len_pos = out.len();
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(b"IDAT");
    let idat_data_start = out.len();
    out.push(0x78);
    out.push(0x01);

    let mut adler_a: u32 = 1;
    let mut adler_b: u32 = 0;
    let mut remaining = total_raw;
    let mut col = 0usize;
    let mut rng_state: u64 = 20_261_115;

    if total_raw == 0 {
        out.push(0x01);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    } else {
        while remaining > 0 {
            let block_len = remaining.min(65535);
            let is_final = block_len == remaining;
            out.push(if is_final { 0x01 } else { 0x00 });
            out.extend_from_slice(&(block_len as u16).to_le_bytes());
            out.extend_from_slice(&(!(block_len as u16)).to_le_bytes());
            for _ in 0..block_len {
                let byte = if col == 0 {
                    0u8
                } else {
                    next_noise(&mut rng_state)
                };
                col += 1;
                if col == row_bytes {
                    col = 0;
                }
                out.push(byte);
                adler_a += byte as u32;
                if adler_a >= 65521 {
                    adler_a -= 65521;
                }
                adler_b += adler_a;
                if adler_b >= 65521 {
                    adler_b -= 65521;
                }
            }
            remaining -= block_len;
        }
    }

    let adler = (adler_b << 16) | adler_a;
    out.extend_from_slice(&adler.to_be_bytes());
    let idat_len = (out.len() - idat_data_start) as u32;
    out[idat_len_pos..idat_len_pos + 4].copy_from_slice(&idat_len.to_be_bytes());
    let crc = crc32(&out[idat_len_pos + 4..]);
    out.extend_from_slice(&crc.to_be_bytes());

    push_png_chunk(&mut out, b"IEND", &[]);
    out
}

pub fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    const DOS_TIME: u16 = 0;
    const DOS_DATE: u16 = 0x0021; // 1980-01-01

    let mut out = Vec::new();
    let mut central = Vec::new();

    for &(name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        let name_len = name.len() as u16;

        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&DOS_TIME.to_le_bytes());
        out.extend_from_slice(&DOS_DATE.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&DOS_TIME.to_le_bytes());
        central.extend_from_slice(&DOS_DATE.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);

    let count = entries.len() as u16;
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

pub fn write_zip_file(path: &std::path::Path, entries: &[(&str, &[u8])]) -> Result<(), String> {
    std::fs::write(path, build_zip(entries))
        .map_err(|e| format!("failed to write {}: {e}", path.display()))
}

#[cfg(test)]
mod binary_tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for &b in bytes {
            out.push(char::from_digit((b >> 4) as u32, 16).unwrap());
            out.push(char::from_digit((b & 0x0F) as u32, 16).unwrap());
        }
        out
    }

    #[test]
    fn sha1_known_vectors() {
        assert_eq!(
            hex(&sha1(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex(&sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        assert_eq!(
            hex(&sha1(&vec![b'a'; 1_000_000])),
            "34aa973cd4c4daa4f61eeb2bdbad27316534016f"
        );
    }

    #[test]
    fn base64_known_values() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"M"), "TQ==");
        assert_eq!(base64_encode(b"Ma"), "TWE=");
        assert_eq!(base64_encode(b"Man"), "TWFu");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_decode("TWFu").unwrap(), b"Man");
        assert_eq!(base64_decode("TWE=").unwrap(), b"Ma");
        assert_eq!(base64_decode("TWE").unwrap(), b"Ma");
        assert_eq!(base64_decode("TQ==").unwrap(), b"M");
        assert_eq!(base64_decode("TQ").unwrap(), b"M");
        assert_eq!(base64_decode(" T W\nF\tu \r\n").unwrap(), b"Man");
        assert_eq!(base64_decode("").unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn base64_roundtrip() {
        for len in 0..=10 {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            let encoded = base64_encode(&data);
            assert_eq!(base64_decode(&encoded).unwrap(), data);
            assert_eq!(base64_decode(&encoded.trim_end_matches('=')).unwrap(), data);
        }
        let all: Vec<u8> = (0..=255u8).collect();
        let encoded = base64_encode(&all);
        assert_eq!(base64_decode(&encoded).unwrap(), all);
    }

    #[test]
    fn base64_rejects_invalid() {
        for bad in ["!!!!", "TQ=", "TQ===", "A", "=TQ==", "TQ==TQ==", "AA=A", "A==="] {
            assert!(base64_decode(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn crc32_and_adler32_known_values() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler32(b""), 1);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn png_1x1_bytes() {
        let png = png_1x1();
        assert_eq!(png.len(), 70);
        assert_eq!(&png[..8], &PNG_SIGNATURE);
        assert_eq!(
            hex(&png),
            "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d4944415478da63fccfc0500f000485018084a98c210000000049454e44ae426082"
        );
    }

    #[test]
    fn tall_png_structure() {
        let png = tall_png(20, 10);
        assert_eq!(&png[..8], &PNG_SIGNATURE);
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes([png[16], png[17], png[18], png[19]]), 20);
        assert_eq!(u32::from_be_bytes([png[20], png[21], png[22], png[23]]), 10);
        assert_eq!(png[24], 8);
        assert_eq!(png[25], 2);
        let ihdr_crc = u32::from_be_bytes([png[29], png[30], png[31], png[32]]);
        assert_eq!(ihdr_crc, crc32(&png[12..29]));
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
        assert_eq!(png, tall_png(20, 10));
    }

    #[test]
    fn zip_structure_and_mimetype_first() {
        let entries: &[(&str, &[u8])] = &[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", b"<container/>"),
        ];
        let zip = build_zip(entries);

        assert_eq!(&zip[..4], &0x0403_4B50u32.to_le_bytes());
        assert_eq!(u16::from_le_bytes([zip[8], zip[9]]), 0);
        assert_eq!(u16::from_le_bytes([zip[26], zip[27]]), 8);
        assert_eq!(&zip[30..38], b"mimetype");
        assert_eq!(&zip[38..58], b"application/epub+zip");

        let eocd = zip.len() - 22;
        assert_eq!(&zip[eocd..eocd + 4], &0x0605_4B50u32.to_le_bytes());
        assert_eq!(u16::from_le_bytes([zip[eocd + 10], zip[eocd + 11]]), 2);
        assert_eq!(u16::from_le_bytes([zip[eocd + 20], zip[eocd + 21]]), 0);
        let cd_size = u32::from_le_bytes([
            zip[eocd + 12],
            zip[eocd + 13],
            zip[eocd + 14],
            zip[eocd + 15],
        ]) as usize;
        let cd_offset = u32::from_le_bytes([
            zip[eocd + 16],
            zip[eocd + 17],
            zip[eocd + 18],
            zip[eocd + 19],
        ]) as usize;
        assert_eq!(cd_offset + cd_size, eocd);
        assert_eq!(&zip[cd_offset..cd_offset + 4], &0x0201_4B50u32.to_le_bytes());

        let mut pos = cd_offset;
        for i in 0..2 {
            assert_eq!(&zip[pos..pos + 4], &0x0201_4B50u32.to_le_bytes());
            let nlen = u16::from_le_bytes([zip[pos + 28], zip[pos + 29]]) as usize;
            let local_offset =
                u32::from_le_bytes([zip[pos + 42], zip[pos + 43], zip[pos + 44], zip[pos + 45]])
                    as usize;
            if i == 0 {
                assert_eq!(local_offset, 0);
            } else {
                assert_eq!(local_offset, 38 + 20);
            }
            pos += 46 + nlen;
        }
        assert_eq!(pos, cd_offset + cd_size);
    }

    #[test]
    fn write_zip_file_roundtrip() {
        let path = std::env::temp_dir().join(format!("binhelp-test-{}.zip", std::process::id()));
        let entries: &[(&str, &[u8])] = &[("mimetype", b"application/epub+zip")];
        write_zip_file(&path, entries).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(bytes, build_zip(entries));
    }
}
