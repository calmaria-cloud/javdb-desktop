use crate::client::{WorkerCmd, WorkerEvent};
use crate::tunnel::TunnelConfig;
use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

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

/// 相关推荐给的是竖版小图。同一 CDN 的横版封面保留文件名、分桶和查询参数。
pub(crate) fn full_cover_url(thumb: &str) -> Option<String> {
    if !thumb.contains("/thumbs/") || !crate::net_guard::is_image_cdn_host(thumb) {
        return None;
    }
    let mut url = url::Url::parse(thumb).ok()?;
    let path = url.path();
    if !path.starts_with("/thumbs/") && !path.starts_with("/rhe951l4q/thumbs/") {
        return None;
    }
    url.set_path(&path.replacen("/thumbs/", "/covers/", 1));
    Some(url.into())
}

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

/// 网格与大图共用同一纹理。常规截图保留 1080p 细节，超大图仍保留原始磁盘缓存。
pub(crate) fn display_image(
    image: image::DynamicImage,
    url: &str,
    max_texture_side: usize,
) -> ColorImage {
    let limit = if url.contains("/samples/") {
        2048
    } else {
        1280
    };
    let limit = max_texture_side.clamp(1, limit) as u32;
    let image = if image.width().max(image.height()) > limit {
        image.thumbnail(limit, limit)
    } else {
        image
    };
    let rgba = image.into_rgba8();
    let (w, h) = rgba.dimensions();
    ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba)
}

pub enum ImgState {
    Loading,
    Ready { tex: TextureHandle, w: u32, h: u32 },
    Failed(String),
}

pub struct ImageCache {
    pub entries: HashMap<String, ImgState>,
    last_used: HashMap<String, Instant>,
    next_trim: Option<Instant>,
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
            next_trim: None,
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

    pub(crate) fn trim_if_due(&mut self) {
        if self.next_trim.is_some_and(|due| Instant::now() >= due) {
            self.evict_if_needed();
        }
    }

    pub fn evict_if_needed(&mut self) {
        // 48M 个 RGBA 像素加上缩小采样层约为 256 MiB。按实际纹理尺寸计数。
        const MAX_PIXELS: usize = 48 * 1024 * 1024;
        self.next_trim = None;
        let pixels = |entry: &ImgState| match entry {
            ImgState::Ready { w, h, .. } => *w as usize * *h as usize,
            _ => 0,
        };
        let mut total_pixels = self.entries.values().map(pixels).sum::<usize>();
        if self.entries.len() <= self.max_memory_entries && total_pixels <= MAX_PIXELS {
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
        for (url, _) in ready {
            if self.entries.len() <= target && total_pixels <= MAX_PIXELS {
                break;
            }
            // 一屏可能同时显示很多图，避免一边显示、一边淘汰和重新请求同一张。
            if self.entries.len() <= self.max_memory_entries
                && self
                    .last_used
                    .get(&url)
                    .is_some_and(|t| t.elapsed().as_secs() == 0)
            {
                continue;
            }
            if let Some(removed) = self.entries.remove(&url) {
                total_pixels -= pixels(&removed);
            }
            self.last_used.remove(&url);
        }
        // 最后一批图片下载完成后也要回收已离屏的纹理，避免快速翻页后一直超出预算。
        if total_pixels > MAX_PIXELS {
            self.next_trim = Some(Instant::now() + Duration::from_secs(1));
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
        self.next_trim = None;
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

    /// 大图和小图使用各自的缓存键。大图加载中可以沿用已就绪的小图，
    /// 只有大图失败时才另发小图请求，重试成功后自动换回大图。
    pub(crate) fn request_with_fallback(
        &mut self,
        ctx: &Context,
        cmd_tx: &Sender<WorkerCmd>,
        url: &str,
        thumb: &str,
        proxy: &str,
        base_url: &str,
    ) -> Option<(TextureHandle, u32, u32)> {
        let image = self.request(ctx, cmd_tx, url, proxy, base_url);
        if image.is_some() || thumb.is_empty() || url == thumb {
            return image;
        }
        if url.is_empty()
            || matches!(self.entries.get(url), Some(ImgState::Failed(_)))
            || matches!(self.entries.get(thumb), Some(ImgState::Ready { .. }))
        {
            return self.request(ctx, cmd_tx, thumb, proxy, base_url);
        }
        None
    }

    pub(crate) fn retry_failed(&mut self, url: &str) {
        if matches!(self.entries.get(url), Some(ImgState::Failed(_))) {
            self.entries.remove(url);
            self.last_used.remove(url);
        }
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
        let (url, generation) = match ev {
            WorkerEvent::ImageReady {
                url, generation, ..
            }
            | WorkerEvent::ImageLoaded {
                url, generation, ..
            } => (url, generation),
            _ => return,
        };
        if *generation != self.generation
            || !matches!(self.entries.get(url), Some(ImgState::Loading))
        {
            return;
        }
        let decoded = match ev {
            WorkerEvent::ImageReady { image, .. } => Ok(image.clone()),
            // 保留非 UI 客户端按原始字节传递的接口。
            WorkerEvent::ImageLoaded { data, .. } => data
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|bytes| decode_image(bytes))
                .map(|img| display_image(img, url, ctx.input(|i| i.max_texture_side)).into()),
            _ => return,
        };
        let state = match decoded {
            Ok(image) => {
                let [w, h] = image.size;
                // 缩小显示时过滤高频锯齿，1:1 预览仍使用原始纹理。
                let options =
                    TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
                let tex = ctx.load_texture(url.clone(), image, options);
                ImgState::Ready {
                    tex,
                    w: w as u32,
                    h: h as u32,
                }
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
    fn related_covers_upgrade_only_known_cdn_thumbnail_paths() {
        let detail = crate::parser::parse_movie_detail(
            include_str!("../tests/fixtures/detail_z4m14b.html"),
            "https://javdb.com/v/z4m14b",
        )
        .unwrap();
        let thumb = &detail.related_groups[0].items[0].cover_url;
        assert_eq!(
            full_cover_url(thumb).as_deref(),
            Some("https://c0.jdbstatic.com/covers/a8/a8Bad4.jpg")
        );
        assert_eq!(
            full_cover_url("https://tp.spfcas.com/rhe951l4q/thumbs/ab/Ab.jpg?v=1").as_deref(),
            Some("https://tp.spfcas.com/rhe951l4q/covers/ab/Ab.jpg?v=1")
        );
        for other in [
            "https://example.org/thumbs/ab/Ab.jpg",
            "https://jdbstatic.com.example.org/thumbs/ab/Ab.jpg",
            "https://c0.jdbstatic.com/covers/ab/Ab.jpg?ref=/thumbs/old",
            "https://c0.jdbstatic.com/actors/thumbs/ab/Ab.jpg",
        ] {
            assert!(full_cover_url(other).is_none());
        }
    }

    #[test]
    fn original_and_thumbnail_have_independent_requests_and_cache_entries() {
        let mut images = ImageCache::new(PathBuf::new());
        images.set_watermark_free(false);
        let ctx = Context::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let full = "https://cdn.invalid/samples/ab/Ab_l_0.jpg";
        let small = "https://cdn.invalid/samples/ab/Ab_s_0.jpg";
        let request = |cache: &mut ImageCache| {
            cache.request_with_fallback(&ctx, &tx, full, small, "", "https://site.invalid")
        };
        assert!(request(&mut images).is_none());
        assert!(request(&mut images).is_none());
        assert!(
            matches!(rx.try_recv(), Ok(WorkerCmd::FetchImage { url, cache_key, .. })
            if url == full && cache_key == full)
        );
        assert!(rx.try_recv().is_err());

        let finish = |cache: &mut ImageCache, url: &str, data| {
            cache.handle_event(
                &ctx,
                &WorkerEvent::ImageLoaded {
                    url: url.to_string(),
                    generation: cache.generation,
                    data,
                },
            );
        };
        let png = |w, h| {
            let mut buf = std::io::Cursor::new(Vec::new());
            image::RgbImage::new(w, h)
                .write_to(&mut buf, image::ImageFormat::Png)
                .unwrap();
            Ok(buf.into_inner())
        };
        finish(&mut images, full, Err("404".into()));
        assert!(request(&mut images).is_none());
        assert!(
            matches!(rx.try_recv(), Ok(WorkerCmd::FetchImage { url, cache_key, .. })
            if url == small && cache_key == small)
        );
        finish(&mut images, small, png(16, 9));
        assert_eq!(request(&mut images).unwrap().0.size(), [16, 9]);

        // 模拟重试窗口到期。大图回来前仍用缓存的小图，成功后网格与预览共用纹理。
        images.last_used.remove(full);
        assert_eq!(request(&mut images).unwrap().0.size(), [16, 9]);
        assert!(matches!(rx.try_recv(), Ok(WorkerCmd::FetchImage { url, .. }) if url == full));
        finish(&mut images, full, png(640, 360));
        let (tex, w, h) = request(&mut images).unwrap();
        assert_eq!((w, h), (640, 360));
        let preview = images.request(&ctx, &tx, full, "", "").unwrap();
        assert_eq!(tex.id(), preview.0.id());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn display_images_keep_hd_samples_and_obey_renderer_limits() {
        let sample = "https://cdn.invalid/samples/a.jpg";
        let hd = || image::DynamicImage::new_rgb8(1920, 1080);
        assert_eq!(display_image(hd(), sample, 4096).size, [1920, 1080]);
        assert_eq!(display_image(hd(), sample, 1024).size, [1024, 576]);
        let large = image::DynamicImage::new_rgb8(2400, 1200);
        assert_eq!(display_image(large, sample, 4096).size, [2048, 1024]);
    }

    #[test]
    fn manual_retry_keeps_the_inflight_request_and_ignores_stale_pixels() {
        let ctx = Context::default();
        let mut cache = ImageCache::new(PathBuf::new());
        let url = "http://cdn.invalid/samples/sample.jpg";
        let (tx, rx) = std::sync::mpsc::channel();
        let request = |c: &mut ImageCache| c.request(&ctx, &tx, url, "", "");
        cache
            .entries
            .insert(url.into(), ImgState::Failed("404".into()));
        cache.touch(url);
        assert!(request(&mut cache).is_none());
        assert!(rx.try_recv().is_err());
        cache.retry_failed(url);
        assert!(request(&mut cache).is_none());
        assert!(rx.try_recv().is_ok());
        cache.retry_failed(url);
        assert!(request(&mut cache).is_none());
        assert!(rx.try_recv().is_err());
        let event = |generation| WorkerEvent::ImageReady {
            url: url.to_string(),
            generation,
            image: std::sync::Arc::new(ColorImage::new([96, 54], egui::Color32::BLACK)),
        };
        cache.handle_event(&ctx, &event(cache.generation + 1));
        assert!(request(&mut cache).is_none());
        cache.handle_event(&ctx, &event(cache.generation));
        assert_eq!(request(&mut cache).unwrap().0.size(), [96, 54]);
    }

    #[test]
    fn oversized_batch_releases_offscreen_images_without_another_download() {
        let ctx = Context::default();
        let mut cache = ImageCache::new(PathBuf::new());
        // 只模拟纹理元数据，避免测试本身分配数百兆像素缓冲区。
        let tex = ctx.load_texture(
            "mock",
            ColorImage::new([1, 1], egui::Color32::BLACK),
            TextureOptions::LINEAR,
        );
        for i in 0..14 {
            let key = format!("sample{i}");
            cache.touch(&key);
            cache.entries.insert(
                key,
                ImgState::Ready {
                    tex: tex.clone(),
                    w: 2048,
                    h: 2048,
                },
            );
        }
        cache.evict_if_needed();
        assert!(cache.next_trim.is_some());
        assert_eq!(cache.entries.len(), 14);
        let now = Instant::now();
        for key in ["sample2", "sample4"] {
            cache
                .last_used
                .insert(key.into(), now - Duration::from_secs(2));
        }
        cache.next_trim = Some(now);
        cache.trim_if_due();
        assert_eq!(cache.entries.len(), 12);
        assert!(!cache.entries.contains_key("sample2") && !cache.entries.contains_key("sample4"));
        assert!(cache.next_trim.is_none());
    }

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
