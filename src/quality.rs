//! 磁链质量评分、infohash 解析、去重与提交链接校验。
//!
//! 纯函数模块，方便单元测试；不涉及网络与 UI。

use crate::model::MagnetItem;

/// FNV-1a 64bit，十六进制输出，用于无 infohash 的链接做稳定键。
pub fn fnv1a_hex(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// 32 位 base32（BTIH 常用编码，字母表 A-Z2-7）解码为 20 字节。
pub fn base32_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for ch in input.bytes() {
        let val = match ch {
            b'A'..=b'Z' => (ch - b'A') as u32,
            b'a'..=b'z' => (ch - b'a') as u32,
            b'2'..=b'7' => (ch - b'2') as u32 + 26,
            b'=' => continue,
            _ => return None,
        };
        buffer = (buffer << 5) | val;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// 从磁力链接中提取 BTIH infohash，统一为 40 位小写十六进制。
/// 支持 hex(40) 与 base32(32) 两种 xt 形式，也支持百分号编码。
pub fn magnet_infohash(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    let idx = lower.find("magnet:?")?;
    let query = &url[idx + "magnet:?".len()..];
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=')?;
        if k.eq_ignore_ascii_case("xt") {
            let decoded = percent_decode(v);
            let dlower = decoded.to_ascii_lowercase();
            let rest = dlower.strip_prefix("urn:btih:")?;
            let rest = rest.trim();
            if rest.len() == 40 && rest.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Some(rest.to_string());
            }
            if rest.len() == 32 && rest.bytes().all(|b| b.is_ascii_alphanumeric()) {
                let bytes = base32_decode(rest)?;
                if bytes.len() == 20 {
                    return Some(bytes_to_hex(&bytes));
                }
            }
            return None;
        }
    }
    None
}

/// 磁链稳定键：优先 infohash；ed2k 或无 hash 的链接退化为 `u:<fnv>`。
pub fn magnet_key(url: &str) -> String {
    match magnet_infohash(url) {
        Some(h) => h,
        None => format!("u:{}", fnv1a_hex(url.trim())),
    }
}

/// 简单百分号解码（+ 不转空格，供 magnet dn 解析使用）。
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn contains_any(hay: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| hay.contains(n))
}

/// 磁链质量评估结果。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quality {
    pub score: i32,
    pub resolution: String,
    pub cn: bool,
    pub hdr: bool,
    pub codec: String,
    pub size_mb: f64,
    pub reasons: Vec<String>,
}

impl Quality {
    /// 一行摘要，例如 `1080p · 中字 · HEVC · 82 分`。
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.resolution.is_empty() {
            parts.push(self.resolution.clone());
        }
        if self.cn {
            parts.push("中字".into());
        }
        if self.hdr {
            parts.push("HDR".into());
        }
        if !self.codec.is_empty() {
            parts.push(self.codec.clone());
        }
        parts.push(format!("{} 分", self.score));
        parts.join(" · ")
    }

    /// 简短等级：S / A / B / C，用于列表里的彩色徽章。
    pub fn grade(&self) -> &'static str {
        grade_for(self.score)
    }
}

/// 分数 → 等级：S ≥ 50、A ≥ 30、B ≥ 12、其余 C。
pub fn grade_for(score: i32) -> &'static str {
    if score >= 50 {
        "S"
    } else if score >= 30 {
        "A"
    } else if score >= 12 {
        "B"
    } else {
        "C"
    }
}

/// 综合评分：分辨率、中字、编码、HDR、标签与体积合理性。
/// 满分约 100，允许负分（体积过小等异常磁链）。
pub fn score_magnet(m: &MagnetItem) -> Quality {
    let hay = format!("{} {} {}", m.name, m.meta, m.tags.join(" ")).to_lowercase();
    let mut reasons: Vec<String> = Vec::new();
    let mut score: i32 = 0;

    let resolution = if contains_any(&hay, &["2160p", "2160", "4k", "uhd"]) {
        "4K"
    } else if contains_any(&hay, &["1080p", "1080", "fhd"]) {
        "1080p"
    } else if contains_any(&hay, &["720p", "720"]) {
        "720p"
    } else {
        ""
    };
    match resolution {
        "4K" => {
            score += 25;
            reasons.push("4K +25".into());
        }
        "1080p" => {
            score += 15;
            reasons.push("1080p +15".into());
        }
        "720p" => {
            score += 6;
            reasons.push("720p +6".into());
        }
        _ => {}
    }

    if m.tags.iter().any(|t| t.contains("高清")) {
        score += 10;
        reasons.push("高清标签 +10".into());
    }

    let cn = contains_any(
        &hay,
        &[
            "中字",
            "中文字幕",
            "中文字幕",
            "字幕",
            "簡繁",
            "简繁",
            "chs",
            "cht",
            "subtitle",
            "subbed",
            "-c.",
            "_c.",
        ],
    ) || m
        .tags
        .iter()
        .any(|t| t.contains("字幕") || t.contains("中字"));
    if cn {
        score += 15;
        reasons.push("中字/字幕 +15".into());
    }

    let hdr = contains_any(&hay, &["hdr10", "hdr", "dolby vision", "dovi", " dolby "]);
    if hdr {
        score += 5;
        reasons.push("HDR +5".into());
    }

    let codec = if contains_any(&hay, &["hevc", "h265", "h.265", "x265"]) {
        "HEVC"
    } else if contains_any(&hay, &["av1"]) {
        "AV1"
    } else if contains_any(&hay, &["h264", "h.264", "x264", "avc"]) {
        "H264"
    } else {
        ""
    };
    match codec {
        "HEVC" => {
            score += 3;
            reasons.push("HEVC +3".into());
        }
        "AV1" => {
            score += 3;
            reasons.push("AV1 +3".into());
        }
        "H264" => {
            score += 1;
        }
        _ => {}
    }

    if m.size_mb >= 8000.0 {
        score += 8;
        reasons.push("大体积 +8".into());
    } else if m.size_mb >= 1500.0 {
        score += 4;
    } else if m.size_mb > 0.0 && m.size_mb < 200.0 {
        score -= 10;
        reasons.push("体积过小 -10".into());
    }

    Quality {
        score: score.clamp(-50, 100),
        resolution: resolution.to_string(),
        cn,
        hdr,
        codec: codec.to_string(),
        size_mb: m.size_mb,
        reasons,
    }
}

/// 磁链列表的一行视图（带质量与去重信息）。
#[derive(Clone, Debug)]
pub struct MagnetView {
    pub item: MagnetItem,
    pub quality: Quality,
    pub key: String,
    pub hash: Option<String>,
    /// 与代表项 infohash 相同的重复条目数（含自身，至少为 1）。
    pub duplicates: usize,
}

/// 按 infohash 去重：同 hash 只保留评分最高（并列取体积最大）的一条，并记录重复数量。
pub fn dedupe_magnets(items: &[MagnetItem]) -> Vec<MagnetView> {
    let mut views: Vec<MagnetView> = Vec::new();
    for m in items {
        let q = score_magnet(m);
        let hash = magnet_infohash(&m.url);
        let key = magnet_key(&m.url);
        if let Some(existing) = views.iter_mut().find(|v| v.key == key) {
            existing.duplicates += 1;
            let better = q.score > existing.quality.score
                || (q.score == existing.quality.score && m.size_mb > existing.quality.size_mb);
            if better {
                let dups = existing.duplicates;
                *existing = MagnetView {
                    item: m.clone(),
                    quality: q,
                    key,
                    hash,
                    duplicates: dups,
                };
            }
        } else {
            views.push(MagnetView {
                item: m.clone(),
                quality: q,
                key,
                hash,
                duplicates: 1,
            });
        }
    }
    views
}

// ---------------------------------------------------------------------------
// 提交磁链（UGC）链接校验：与 JavDB 前端 `magnet-submit` 控制器的规则保持一致
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedLink {
    pub kind: String, // "magnet" | "ed2k"
    pub name_hint: String,
    pub size_mb: Option<u64>,
    pub files_count: Option<u32>,
}

fn clean_name(raw: &str) -> String {
    let collapsed: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || c == '\t' || c == '\n' || c == '\r' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let joined: String = collapsed.split_whitespace().collect::<Vec<_>>().join(" ");
    joined
        .chars()
        .take(255)
        .collect::<String>()
        .trim()
        .to_string()
}

fn bytes_to_size_mb(bytes: u64) -> Option<u64> {
    if bytes == 0 {
        return None;
    }
    let mb = (bytes + 1048575) / 1048576;
    if mb > 1048576 {
        None
    } else {
        Some(mb)
    }
}

/// 校验并解析用户粘贴的磁力 / ED2K 链接；返回用于自动填表的名称、大小与文件数。
pub fn parse_submission_link(input: &str) -> Result<ParsedLink, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("请粘贴磁力链接或 ED2K 链接".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    let m_pos = lower.find("magnet:?");
    let e_pos = lower.find("ed2k://");
    let (pos, is_magnet) = match (m_pos, e_pos) {
        (Some(a), Some(b)) => {
            if a == b {
                return Err("无法识别，请贴上一條有效的磁力鏈接或 ED2K 鏈接".into());
            }
            if a < b {
                (a, true)
            } else {
                (b, false)
            }
        }
        (Some(a), None) => (a, true),
        (None, Some(b)) => (b, false),
        (None, None) => return Err("无法识别，请贴上一條有效的磁力鏈接或 ED2K 鏈接".into()),
    };
    let tail = &trimmed[pos..];
    // 只取链接本身（空白之后的内容忽略）
    let link = tail.split_whitespace().next().unwrap_or(tail);
    if is_magnet {
        let query = link
            .split_once('?')
            .map(|(_, q)| q)
            .ok_or_else(|| "磁力链接缺少查询参数".to_string())?;
        let mut xt_ok = false;
        let mut name: Option<String> = None;
        let mut size: Option<u64> = None;
        for pair in query.split('&') {
            let Some((k, v)) = pair.split_once('=') else {
                continue;
            };
            match k.to_ascii_lowercase().as_str() {
                "xt" if !xt_ok => {
                    let decoded = percent_decode(v);
                    let dl = decoded.to_ascii_lowercase();
                    if let Some(rest) = dl.strip_prefix("urn:btih:") {
                        let rest = rest.trim();
                        let valid = (rest.len() == 40
                            && rest.bytes().all(|b| b.is_ascii_hexdigit()))
                            || (rest.len() == 32
                                && rest.bytes().all(|b| b.is_ascii_alphanumeric()));
                        if valid {
                            xt_ok = true;
                        }
                    }
                    if !xt_ok {
                        return Err(
                            "磁力链接的 xt 不是有效的 BTIH（40 位十六进制或 32 位 Base32）".into(),
                        );
                    }
                }
                "dn" if name.is_none() => {
                    let raw = percent_decode(&v.replace('+', " "));
                    name = Some(clean_name(&raw));
                }
                "xl" if size.is_none() => {
                    if let Ok(n) = v.parse::<u64>() {
                        size = bytes_to_size_mb(n);
                    }
                }
                _ => {}
            }
        }
        if !xt_ok {
            return Err("磁力链接缺少 xt=urn:btih:… 参数".into());
        }
        Ok(ParsedLink {
            kind: "magnet".into(),
            name_hint: name.unwrap_or_default(),
            size_mb: size,
            files_count: None,
        })
    } else {
        // ed2k://|file|名称|字节数|哈希|/
        let parts: Vec<&str> = link.split('|').collect();
        if parts.len() < 5 || !parts[1].eq_ignore_ascii_case("file") {
            return Err("ED2K 链接格式不正确（应为 ed2k://|file|名称|大小|哈希|/）".into());
        }
        let name = clean_name(&percent_decode(parts[2]));
        let size = parts[3].parse::<u64>().ok().and_then(bytes_to_size_mb);
        let hash = parts[4];
        if hash.len() != 32 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("ED2K 链接哈希不是 32 位十六进制".into());
        }
        Ok(ParsedLink {
            kind: "ed2k".into(),
            name_hint: name,
            size_mb: size,
            files_count: Some(1),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(name: &str, size_mb: f64, tags: &[&str]) -> MagnetItem {
        MagnetItem {
            url: "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".into(),
            name: name.into(),
            meta: String::new(),
            date: String::new(),
            tags: tags.iter().map(|s| s.to_string()).collect(),
            size_mb,
            files: 0,
        }
    }

    #[test]
    fn infohash_hex_and_base32() {
        let hex = "magnet:?xt=urn:btih:0123456789ABCDEF0123456789ABCDEF01234567&dn=x";
        assert_eq!(
            magnet_infohash(hex).as_deref(),
            Some("0123456789abcdef0123456789abcdef01234567")
        );
        // base32 of the same 20 bytes
        let b32 = "magnet:?xt=urn:btih:AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH";
        let got = magnet_infohash(b32).unwrap();
        assert_eq!(got.len(), 40);
        assert!(got.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(magnet_infohash("https://example.com").is_none());
    }

    #[test]
    fn score_prefers_4k_cn() {
        let a = mk("ABC-123 4K 中文字幕 HEVC HDR.mkv", 4200.0, &["高清"]);
        let qa = score_magnet(&a);
        assert_eq!(qa.resolution, "4K");
        assert!(qa.cn && qa.hdr && qa.codec == "HEVC");
        assert!(qa.score >= 60, "score={}", qa.score);
        assert_eq!(qa.grade(), "S");
        let b = mk("abc-123.mp4", 80.0, &[]);
        let qb = score_magnet(&b);
        assert!(qa.score > qb.score);
        assert!(qb.score < 0);
    }

    #[test]
    fn dedupe_keeps_best() {
        let mut low = mk("x.mp4", 300.0, &[]);
        low.url = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=low".into();
        let mut high = mk("x 1080p 中字.mkv", 1500.0, &["高清"]);
        high.url = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=high".into();
        let views = dedupe_magnets(&[low, high]);
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].duplicates, 2);
        assert!(views[0].quality.resolution == "1080p");
    }

    #[test]
    fn parse_submission_magnet_and_ed2k() {
        let p = parse_submission_link("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=ABC-123%204K.mp4&xl=1234567890").unwrap();
        assert_eq!(p.kind, "magnet");
        assert_eq!(p.name_hint, "ABC-123 4K.mp4");
        assert_eq!(p.size_mb, Some(1178));
        assert!(parse_submission_link("https://foo").is_err());
        assert!(parse_submission_link("magnet:?xt=urn:btih:zzz").is_err());
        let e = parse_submission_link(
            "ed2k://|file|ABC-123.mp4|104857600|0123456789abcdef0123456789abcdef|/",
        )
        .unwrap();
        assert_eq!(e.kind, "ed2k");
        assert_eq!(e.name_hint, "ABC-123.mp4");
        assert_eq!(e.size_mb, Some(100));
        assert_eq!(e.files_count, Some(1));
    }
}
