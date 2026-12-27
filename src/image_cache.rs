use crate::client::{WorkerCmd, WorkerEvent};
use crate::tunnel::TunnelConfig;
use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::Instant;

pub(crate) fn read_cached_image(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("读取图片失败：{e}"))?;
    let bytes = crate::http_safety::read_limited(file, crate::http_safety::MAX_IMAGE)?;
    Ok(decrypt_app_image(&bytes).into_owned())
}

pub(crate) fn decode_image(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    if bytes.len() > crate::http_safety::MAX_IMAGE {
        return Err("图片文件过大".into());
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|e| format!("图片解码失败：{e}"))
}

/// App 图片 CDN（tp.mllsh.com）使用“首字节为 XOR 密钥、剩余字节异或该密钥”的简单加密。
/// 该函数先检测常见图片魔数；若不是标准图片则尝试单字节异或解出后再验证魔数。
pub fn decrypt_app_image(raw: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    fn is_known_image(b: &[u8]) -> bool {
        b.len() >= 4
            && (b.starts_with(&[0xFF, 0xD8, 0xFF])
                || b.starts_with(&[0x89, b'P', b'N', b'G'])
                || b.starts_with(b"GIF8")
                || (b.starts_with(b"RIFF") && b.len() > 12 && &b[8..12] == b"WEBP"))
    }
    if is_known_image(raw) || raw.len() < 5 {
        return std::borrow::Cow::Borrowed(raw);
    }
    let key = raw[0];
    let dec: Vec<u8> = raw[1..].iter().map(|b| b ^ key).collect();
    if is_known_image(&dec) {
        std::borrow::Cow::Owned(dec)
    } else {
        std::borrow::Cow::Borrowed(raw)
    }
}

const DEFAULT_MOBILE_IMAGE_ENDPOINT: &str = "https://tp.spfcas.com/rhe951l4q";

/// 将网页 CDN 图片地址（如 https://c0.jdbstatic.com/covers/xw/xxx.jpg）映射到官方 App 移动端原始图地址。
/// 非 JavDB 系图片（如第三方头像）原样返回 None，避免误改写。
pub fn mobile_original_url(url: &str, image_endpoint: &str) -> Option<String> {
    mobile_candidate_urls(url, image_endpoint)
        .into_iter()
        .next()
}

/// 生成移动端 CDN 原图候选 URL 列表：优先当前动态 image_endpoint（若根路径自动补 `/rhe951l4q` 桶前缀），
/// 再带 `tp.spfcas.com/rhe951l4q` 兜底。注意线上实测 `tp.mllsh.com` 不带 `/rhe951l4q` 会返回 403。
pub fn mobile_candidate_urls(url: &str, image_endpoint: &str) -> Vec<String> {
    let Ok(u) = url::Url::parse(url.trim()) else {
        return Vec::new();
    };
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    let is_web_cdn = host == "jdbstatic.com" || host.ends_with(".jdbstatic.com");
    let is_mobile_cdn = host == "spfcas.com"
        || host.ends_with(".spfcas.com")
        || host == "mllsh.com"
        || host.ends_with(".mllsh.com");
    if !is_web_cdn && !is_mobile_cdn {
        return Vec::new();
    }
    // 移动端链接若已带桶前缀直接原样返回
    if is_mobile_cdn && u.path().starts_with("/rhe951l4q/") {
        return vec![url.trim().to_string()];
    }
    let orig_path = if u.path().starts_with('/') {
        u.path().to_string()
    } else {
        format!("/{}", u.path())
    };
    let orig_rel = orig_path
        .strip_prefix("/rhe951l4q")
        .unwrap_or(&orig_path)
        .to_string(); // 以 / 开头
    let suffix = match u.query() {
        Some(q) if !q.is_empty() => format!("?{q}"),
        _ => String::new(),
    };

    let mut bases: Vec<String> = Vec::new();
    let ep = image_endpoint.trim().trim_end_matches('/');
    if ep.starts_with("http://") || ep.starts_with("https://") {
        bases.push(ep.to_string());
    }
    bases.push(DEFAULT_MOBILE_IMAGE_ENDPOINT.to_string());
    bases.push("https://tp.mllsh.com/rhe951l4q".to_string());

    let mut out: Vec<String> = Vec::new();
    for b in bases {
        let b_clean = b.trim_end_matches('/');
        let has_subpath = url::Url::parse(b_clean)
            .ok()
            .map(|x| !x.path().trim_matches('/').is_empty())
            .unwrap_or(false);
        let full = if has_subpath {
            // 自定义/默认端点已带子路径（如 /rhe951l4q 或 /img）：拼接去掉桶前缀的相对路径
            format!("{b_clean}{orig_rel}{suffix}")
        } else {
            // 端点是纯根域名（如 https://tp.mllsh.com）：官方移动端桶前缀为 /rhe951l4q
            format!("{b_clean}/rhe951l4q{orig_rel}{suffix}")
        };
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&full)) {
            out.push(full);
        }
    }
    out
}

/// 水印原图模式使用独立缓存键（`wmx2:` 前缀），避免命中升级前缓存的水印网页图。
pub fn image_cache_key(url: &str, watermark_free: bool) -> String {
    if watermark_free && mobile_original_url(url, "").is_some() {
        format!("wmx2:{url}")
    } else {
        url.to_string()
    }
}

pub fn image_disk_hash(key: &str) -> String {
    let hash = key.bytes().fold(14695981039346656037u64, |acc, b| {
        (acc ^ b as u64).wrapping_mul(1099511628211)
    });
    format!("{hash:016x}.img")
}

pub fn cache_disk_path(cache_dir: &std::path::Path, url: &str, watermark_free: bool) -> PathBuf {
    cache_dir.join(image_disk_hash(&image_cache_key(url, watermark_free)))
}

pub enum ImgState {
    Loading,
    Ready { tex: TextureHandle, w: u32, h: u32 },
    Failed(String),
}

pub struct ImageCache {
    pub entries: HashMap<String, ImgState>,
    last_used: HashMap<String, Instant>,
    cache_dir: PathBuf,
    pub tunnel_cfg: TunnelConfig,
    pub manual_proxy: String,
    watermark_free: bool,
    generation: u64,
    /// 内存中最多保留的纹理数量（超出后按 LRU 释放最早的纹理句柄）。
    pub max_memory_entries: usize,
}

impl ImageCache {
    pub fn new(cache_dir: PathBuf) -> Self {
        Self {
            entries: HashMap::new(),
            last_used: HashMap::new(),
            cache_dir,
            tunnel_cfg: TunnelConfig::default(),
            manual_proxy: String::new(),
            watermark_free: true,
            generation: 0,
            max_memory_entries: 240,
        }
    }

    fn touch(&mut self, url: &str) {
        self.last_used.insert(url.to_string(), Instant::now());
    }

    pub fn evict_if_needed(&mut self) {
        if self.entries.len() <= self.max_memory_entries {
            return;
        }
        let mut ready: Vec<(String, Instant)> = self
            .entries
            .iter()
            .filter(|(_, v)| !matches!(v, ImgState::Loading))
            .map(|(k, _)| {
                (
                    k.clone(),
                    self.last_used.get(k).copied().unwrap_or_else(Instant::now),
                )
            })
            .collect();
        ready.sort_by_key(|(_, t)| *t);
        let target = self
            .max_memory_entries
            .saturating_sub((self.max_memory_entries / 8).min(32));
        let mut cur = self.entries.len();
        for (url, _) in ready {
            if cur <= target {
                break;
            }
            self.entries.remove(&url);
            self.last_used.remove(&url);
            cur -= 1;
        }
    }

    /// 清理过期 / 失败的图片磁盘缓存，返回清理的文件数。
    pub fn clean_disk_cache(&self, max_age_days: u64) -> usize {
        clean_image_disk_cache(&self.cache_dir, max_age_days)
    }

    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.entries.clear();
        self.last_used.clear();
    }

    pub fn set_cache_dir(&mut self, dir: PathBuf) {
        if self.cache_dir != dir {
            self.cache_dir = dir;
            self.invalidate();
        }
    }

    pub fn set_watermark_free(&mut self, value: bool) {
        if self.watermark_free != value {
            self.watermark_free = value;
            self.invalidate();
        }
    }

    /// 根据图片 URL 计算本地缓存文件路径（存在则返回）。
    pub fn cached_file_for_url(&self, url: &str) -> Option<std::path::PathBuf> {
        if url.is_empty() {
            return None;
        }
        let p = cache_disk_path(&self.cache_dir, url, self.watermark_free);
        if p.exists() {
            Some(p)
        } else {
            None
        }
    }

    pub fn effective_cache_key(&self, url: &str) -> String {
        image_cache_key(url, self.watermark_free)
    }

    /// 从磁盘缓存或内存纹理中读取封面 RGBA 图像（用于短评卡片合成）。
    pub fn find_cached_rgba(&self, _ctx: &egui::Context, url: &str) -> Option<image::RgbaImage> {
        let path = self.cached_file_for_url(url)?;
        let bytes = read_cached_image(&path).ok()?;
        decode_image(&bytes).ok().map(|image| image.into_rgba8())
    }

    pub fn request(
        &mut self,
        ctx: &Context,
        cmd_tx: &Sender<WorkerCmd>,
        url: &str,
        proxy: &str,
        base_url: &str,
    ) -> Option<(TextureHandle, u32, u32)> {
        if url.is_empty() {
            return None;
        }
        match self.entries.get(url) {
            Some(ImgState::Ready { tex, w, h }) => {
                let out = (tex.clone(), *w, *h);
                self.touch(url);
                Some(out)
            }
            Some(ImgState::Loading) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(300));
                None
            }
            Some(ImgState::Failed(_)) => {
                // 失败状态保留 30 秒后允许自动重试一次
                let retry = self
                    .last_used
                    .get(url)
                    .map(|t| t.elapsed().as_secs() > 30)
                    .unwrap_or(true);
                if !retry {
                    ctx.request_repaint_after(std::time::Duration::from_secs(1));
                    return None;
                }
                self.entries.remove(url);
                self.request(ctx, cmd_tx, url, proxy, base_url)
            }
            None => {
                // 只对可见请求发任务：由调用方（虚拟滚动或网格）调用本函数
                self.entries.insert(url.to_string(), ImgState::Loading);
                self.touch(url);
                let use_manual = if self.tunnel_cfg.enabled { "" } else { proxy };
                let cache_key = self.effective_cache_key(url);
                let image_endpoint = if self.watermark_free {
                    crate::domain_manager::image_endpoint()
                } else {
                    String::new()
                };
                if cmd_tx
                    .send(WorkerCmd::FetchImage {
                        url: url.to_string(),
                        proxy: use_manual.to_string(),
                        tunnel: self.tunnel_cfg.clone(),
                        generation: self.generation,
                        base_url: base_url.to_string(),
                        cache_dir: self.cache_dir.clone(),
                        cache_key,
                        watermark_free: self.watermark_free,
                        image_endpoint,
                    })
                    .is_err()
                {
                    self.entries.insert(
                        url.to_string(),
                        ImgState::Failed("图片工作线程已退出".into()),
                    );
                    self.evict_if_needed();
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                None
            }
        }
    }

    pub fn handle_event(&mut self, ctx: &Context, ev: &WorkerEvent) {
        let WorkerEvent::ImageLoaded {
            url,
            data,
            generation,
        } = ev
        else {
            return;
        };
        if *generation != self.generation
            || !matches!(self.entries.get(url), Some(ImgState::Loading))
        {
            return;
        }
        let state = match data
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|bytes| decode_image(bytes))
        {
            Ok(img) => {
                let img = if img.width().max(img.height()) > 1280 {
                    img.thumbnail(1280, 1280)
                } else {
                    img
                };
                let rgba = img.into_rgba8();
                let (w, h) = rgba.dimensions();
                let ci = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                let tex = ctx.load_texture(url.clone(), ci, TextureOptions::LINEAR);
                ImgState::Ready { tex, w, h }
            }
            Err(e) => ImgState::Failed(e),
        };
        self.entries.insert(url.clone(), state);
        self.touch(url);
        self.evict_if_needed();
    }
}

fn owned_cache_name(name: &str, html: bool) -> bool {
    let hash = if html {
        let Some(stem) = name.strip_suffix(".html") else {
            return false;
        };
        ["public_list_v2_", "public_detail_v2_", "list_", "detail_"]
            .into_iter()
            .find_map(|prefix| stem.strip_prefix(prefix))
    } else {
        name.strip_suffix(".img")
    };
    hash.is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn clean_dir(dir: &std::path::Path, html: bool, limit: std::time::Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            if !owned_cache_name(&entry.file_name().to_string_lossy(), html)
                || !entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                return false;
            }
            let age_ok = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > limit);
            age_ok && std::fs::remove_file(entry.path()).is_ok()
        })
        .count()
}

/// 仅清理客户端生成的缓存。自定义图片目录可能同时存放用户文档、照片和磁盘镜像。
pub fn clean_image_disk_cache(dir: &std::path::Path, max_age_days: u64) -> usize {
    let limit = std::time::Duration::from_secs(max_age_days.max(1).saturating_mul(86400));
    clean_dir(dir, false, limit)
        + clean_dir(
            &crate::config::default_data_dir().join("html_cache"),
            true,
            limit,
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_cache_folder_keeps_unrelated_files() {
        let dir = std::env::temp_dir().join(format!("javdb_mixed_cache_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let original = [
            "notes.txt",
            "我的照片.jpg",
            "backup.img",
            "1234567890abcdef.png",
            "z234567890abcdef.img",
            "detail_report.html",
        ];
        for name in original.into_iter().chain([
            "0123456789abcdef.img",
            "list_1234567890abcdef.html",
            "public_detail_v2_0123456789abcdef.html",
        ]) {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            file.set_modified(
                std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86400),
            )
            .unwrap();
        }
        let age = std::time::Duration::from_secs(30 * 86400);
        assert_eq!(clean_dir(&dir, false, age), 1);
        assert!(dir.join("list_1234567890abcdef.html").exists());
        assert_eq!(clean_dir(&dir, true, age), 2);
        for name in original {
            assert!(dir.join(name).exists());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_entries_are_bounded_and_old_mode_responses_are_ignored() {
        let mut images = ImageCache::new(PathBuf::new());
        images.max_memory_entries = 3;
        let ctx = Context::default();
        for i in 0..10 {
            let url = format!("url{i}");
            images.entries.insert(url.clone(), ImgState::Loading);
            images.handle_event(
                &ctx,
                &WorkerEvent::ImageLoaded {
                    url,
                    data: Err("offline".into()),
                    generation: 0,
                },
            );
        }
        assert_eq!(images.entries.len(), 3);
        images.set_watermark_free(false);
        assert!(images.entries.is_empty() && images.last_used.is_empty());
        images.entries.insert("new".into(), ImgState::Loading);
        images.handle_event(
            &ctx,
            &WorkerEvent::ImageLoaded {
                url: "new".into(),
                data: Err("old".into()),
                generation: 0,
            },
        );
        assert!(matches!(images.entries["new"], ImgState::Loading));
        images.set_cache_dir(PathBuf::from("changed"));
        assert!(images.entries.is_empty());
    }

    #[test]
    fn xor_decrypt_and_plain_passthrough() {
        // 构造一张真实 PNG 字节再按官方 XOR 规则编码
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            8,
            8,
            image::Rgb([10, 20, 30]),
        ));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        let plain = buf.into_inner();

        // 明文直接透传
        let direct = decrypt_app_image(&plain);
        assert_eq!(&*direct, plain.as_slice());

        // 官方规则：首字节放密钥，后续每字节 XOR 密钥
        let key = 0x3du8;
        let mut enc = vec![key];
        enc.extend(plain.iter().map(|b| b ^ key));
        let dec = decrypt_app_image(&enc);
        assert_eq!(dec.as_ref(), plain.as_slice());
        assert_eq!(&dec[..4], &[0x89, b'P', b'N', b'G']);
    }

    #[test]
    fn mobile_cdn_url_mapping_and_cache_namespace() {
        let u = "https://c0.jdbstatic.com/covers/xw/XWYgG.jpg";
        assert_eq!(
            mobile_original_url(u, "").unwrap(),
            "https://tp.spfcas.com/rhe951l4q/covers/xw/XWYgG.jpg"
        );
        assert_eq!(
            mobile_original_url(u, "https://tp.othercdn.net/img").unwrap(),
            "https://tp.othercdn.net/img/covers/xw/XWYgG.jpg"
        );
        assert!(mobile_original_url("https://pics.gfriends.net/a.jpg", "").is_none());
        assert_eq!(
            mobile_original_url(u, "https://tp.mllsh.com").unwrap(),
            "https://tp.mllsh.com/rhe951l4q/covers/xw/XWYgG.jpg"
        );
        let cands = mobile_candidate_urls(u, "https://tp.mllsh.com");
        assert!(cands.contains(&"https://tp.mllsh.com/rhe951l4q/covers/xw/XWYgG.jpg".to_string()));
        assert!(cands.contains(&"https://tp.spfcas.com/rhe951l4q/covers/xw/XWYgG.jpg".to_string()));
        assert_ne!(image_cache_key(u, true), image_cache_key(u, false));
        assert_eq!(
            image_cache_key("https://pics.gfriends.net/a.jpg", true),
            "https://pics.gfriends.net/a.jpg"
        );
        let dir = std::path::Path::new("C:/tmp_test_cache");
        assert_ne!(
            cache_disk_path(dir, u, true),
            cache_disk_path(dir, u, false)
        );
    }
}
