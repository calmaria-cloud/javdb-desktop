//! 图片与网页登录会话分离。固定数量的后台线程处理磁盘命中、下载、校验和写回。
use super::{resolve_proxy, shared_blocking_client, WorkerEvent, CHROME_UA};
use crate::http_safety::{http_url, response_bytes, MAX_IMAGE};
use crate::image_cache::{decode_image, decrypt_app_image, image_disk_hash, mobile_candidate_urls};
use crate::tunnel::{SshTunnel, TunnelConfig};
use reqwest::header::{ACCEPT, REFERER};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex, OnceLock};

pub(super) struct ImageJob {
    pub url: String,
    pub proxy: String,
    pub tunnel: TunnelConfig,
    pub base_url: String,
    pub cache_dir: PathBuf,
    pub cache_key: String,
    pub generation: u64,
    pub watermark_free: bool,
    pub image_endpoint: String,
    pub tunnel_mgr: Arc<Mutex<SshTunnel>>,
    pub events: mpsc::Sender<WorkerEvent>,
    pub ctx: Option<egui::Context>,
}

impl ImageJob {
    fn finish(self, result: Result<(Vec<u8>, image::DynamicImage), String>) {
        let event = match (&self.ctx, result) {
            (Some(ctx), Ok((_, decoded))) => {
                let max_side = ctx.input(|i| i.max_texture_side);
                let image = crate::image_cache::display_image(decoded, &self.url, max_side);
                WorkerEvent::ImageReady {
                    url: self.url,
                    generation: self.generation,
                    image: Arc::new(image),
                }
            }
            (_, data) => WorkerEvent::ImageLoaded {
                url: self.url,
                generation: self.generation,
                data: data.map(|(bytes, _)| bytes),
            },
        };
        let _ = self.events.send(event);
        if let Some(ctx) = self.ctx {
            ctx.request_repaint();
        }
    }

    fn load(&self) -> Result<(Vec<u8>, image::DynamicImage), String> {
        let path = self.cache_dir.join(image_disk_hash(&self.cache_key));
        if let Ok(bytes) = crate::image_cache::read_cached_image(&path) {
            if let Ok(decoded) = decode_image(&bytes) {
                return Ok((bytes, decoded));
            }
        }

        let proxy = resolve_proxy(&self.tunnel_mgr, &self.tunnel, &self.proxy)?;
        let mut candidates = if self.watermark_free {
            mobile_candidate_urls(&self.url, &self.image_endpoint)
        } else {
            Vec::new()
        };
        if !candidates.contains(&self.url) {
            candidates.push(self.url.clone());
        }
        let mut last = String::new();
        for url in candidates {
            let mobile = self.watermark_free && url != self.url;
            match fetch_decoded(&url, &proxy, &self.base_url, mobile) {
                Ok((bytes, decoded)) => {
                    let _ = crate::config::atomic_write_bytes(&path, &bytes);
                    return Ok((bytes, decoded));
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

pub(super) fn queue(job: ImageJob) {
    static POOL: OnceLock<mpsc::SyncSender<ImageJob>> = OnceLock::new();
    let sender = POOL.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<ImageJob>(96);
        let rx = Arc::new(Mutex::new(rx));
        for n in 0..6 {
            let rx = rx.clone();
            let _ = std::thread::Builder::new()
                .name(format!("javdb-image-{n}"))
                .spawn(move || loop {
                    let next = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok(job) = next else { break };
                    let result = job.load();
                    job.finish(result);
                });
        }
        tx
    });
    if let Err(e) = sender.try_send(job) {
        let job = match e {
            mpsc::TrySendError::Full(j) | mpsc::TrySendError::Disconnected(j) => j,
        };
        job.finish(Err("图片队列已满或不可用，请稍后重试".into()));
    }
}

/// 公开封面、头像和海报均不接收 Cookie。只传来源域名，去掉查询参数和页面路径。
pub(crate) fn public_image(
    url: &str,
    proxy: &str,
    referer: &str,
    mobile: bool,
) -> Result<Vec<u8>, String> {
    fetch_decoded(url, proxy, referer, mobile).map(|(bytes, _)| bytes)
}

fn fetch_decoded(
    url: &str,
    proxy: &str,
    referer: &str,
    mobile: bool,
) -> Result<(Vec<u8>, image::DynamicImage), String> {
    let target = http_url(url)?;
    crate::net_guard::background_gate()?;
    let client = shared_blocking_client(
        proxy,
        25,
        if mobile {
            "Dart/3.4 (dart:io)"
        } else {
            CHROME_UA
        },
    )?;
    let mut request = client
        .get(target)
        .header(ACCEPT, "image/webp,image/apng,image/*,*/*;q=0.8");
    if !mobile {
        if let Ok(page) = http_url(referer) {
            request = request.header(REFERER, page.origin().ascii_serialization() + "/");
        }
    }
    let resp = request.send().map_err(|e| e.without_url().to_string())?;
    let status = resp.status().as_u16();
    let retry = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok());
    if crate::net_guard::after_response(resp.url().as_str(), status, retry) {
        return Err("图片请求触发 HTTP 429，已进入冷却".into());
    }
    if !resp.status().is_success() {
        return Err(format!("图片请求失败，HTTP {status}"));
    }
    let raw = response_bytes(resp, MAX_IMAGE)?;
    let bytes = decrypt_app_image(&raw);
    let decoded = decode_image(&bytes)?;
    Ok((bytes.into_owned(), decoded))
}
