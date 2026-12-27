//! 多账号 / 凭证档案（Profiles）管理：
//! 支持保存多套「网页 Cookie + App JWT + App 用户名」组合，一键切换（例如大号 VIP 浏览下载、小号评论提交磁链）。
//! 所有 Cookie / JWT 优先存 Windows 凭据管理器（按档案 ID 隔离键名），不支持时回退 Windows DPAPI 密文；
//! 历史 `profiles.json` 中的 DPAPI 字段会在加载时自动迁移到凭据管理器并清空落盘字段。

use crate::config::{self, migrate_secret, read_secret, store_secret};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct CredentialProfile {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub cookie_enc: String,
    #[serde(default)]
    pub jwt_enc: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub updated_at: u64,
}

impl CredentialProfile {
    fn cookie_cred_key(&self) -> String {
        format!("profile_cookie:{}", self.id)
    }
    fn jwt_cred_key(&self) -> String {
        format!("profile_jwt:{}", self.id)
    }
    pub fn cookie(&self) -> String {
        read_secret(&self.cookie_cred_key(), &self.cookie_enc).unwrap_or_default()
    }
    pub fn set_cookie(&mut self, plain: &str) -> Result<(), String> {
        store_secret(&self.cookie_cred_key(), plain.trim(), &mut self.cookie_enc)
    }
    pub fn jwt(&self) -> String {
        read_secret(&self.jwt_cred_key(), &self.jwt_enc).unwrap_or_default()
    }
    pub fn set_jwt(&mut self, plain: &str) -> Result<(), String> {
        store_secret(&self.jwt_cred_key(), plain.trim(), &mut self.jwt_enc)
    }

    fn migrate_to_cred_store(&mut self) -> bool {
        let cookie = migrate_secret(&self.cookie_cred_key(), &mut self.cookie_enc);
        let jwt = migrate_secret(&self.jwt_cred_key(), &mut self.jwt_enc);
        cookie || jwt
    }

    fn apply_to(&self, cfg: &mut config::AppConfig) -> Result<(), String> {
        // 先完整读取两项。读取失败与档案未存凭据是两种不同情况。
        let ck = read_secret(&self.cookie_cred_key(), &self.cookie_enc)?;
        let jwt = read_secret(&self.jwt_cred_key(), &self.jwt_enc)?;
        let (exp, user) = crate::app_auth::decode_jwt_claims(&jwt);
        cfg.set_cookie_plain(&ck)?;
        cfg.app_auth.set_jwt(&jwt, exp, &user)?;
        // 档案只保存 Cookie / JWT，不能把上一账号的密码带到新账号。
        cfg.app_auth.username.clear();
        cfg.app_auth.set_password("")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ProfileStore {
    #[serde(default)]
    pub profiles: Vec<CredentialProfile>,
    #[serde(default)]
    pub active_id: String,
}

pub fn profiles_path() -> PathBuf {
    crate::config::default_data_dir().join("profiles.json")
}

impl ProfileStore {
    pub fn load() -> Self {
        let mut store: ProfileStore = std::fs::read_to_string(profiles_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut changed = false;
        for p in &mut store.profiles {
            if p.migrate_to_cred_store() {
                changed = true;
            }
        }
        if changed {
            let _ = store.save();
        }
        store
    }

    pub fn save(&self) -> Result<(), String> {
        let path = profiles_path();
        config::ensure_readable_json::<Self>(&path)?;
        let s = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        config::atomic_write_text(&path, &s)
    }

    fn next_id(&self) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut id = format!("prof_{nanos}");
        let mut seq = 0;
        while self.profiles.iter().any(|p| p.id == id) {
            seq += 1;
            id = format!("prof_{nanos}_{seq}");
        }
        id
    }

    /// 保存当前配置里的 Cookie + JWT 到一个新档案（同名更新）。
    pub fn save_current(
        &mut self,
        label: &str,
        cookie: &str,
        jwt: &str,
        note: &str,
    ) -> Result<String, String> {
        let label = label.trim();
        if label.is_empty() {
            return Err("档案名称不能为空".into());
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut next = self.clone();
        let idx = if let Some(idx) = next.profiles.iter().position(|p| p.label == label) {
            idx
        } else {
            next.profiles.insert(
                0,
                CredentialProfile {
                    id: self.next_id(),
                    label: label.to_string(),
                    ..Default::default()
                },
            );
            0
        };
        let ck_key = next.profiles[idx].cookie_cred_key();
        let jwt_key = next.profiles[idx].jwt_cred_key();
        config::with_credential_rollback(&[&ck_key, &jwt_key], || {
            let prof = &mut next.profiles[idx];
            prof.set_cookie(cookie)?;
            prof.set_jwt(jwt)?;
            prof.note = note.to_string();
            prof.updated_at = now;
            next.active_id = prof.id.clone();
            next.save()
        })?;
        *self = next;
        Ok(self.active_id.clone())
    }

    pub fn apply(&mut self, id: &str, cfg: &mut config::AppConfig) -> Result<String, String> {
        let p = self
            .profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or("找不到该档案")?;
        let mut next = self.clone();
        next.active_id = id.to_string();
        config::ensure_readable_json::<Self>(&profiles_path())?;
        config::ensure_readable_json::<config::AppConfig>(&config::config_path())?;
        config::with_credential_rollback(&["cookie", "app_jwt", "app_password"], || {
            let mut updated = cfg.clone();
            p.apply_to(&mut updated)?;
            next.save()?;
            if let Err(e) = config::save_config(&updated) {
                self.save()
                    .map_err(|rollback| format!("{e}；档案状态回滚失败：{rollback}"))?;
                return Err(e);
            }
            *cfg = updated;
            Ok(())
        })?;
        let label = p.label.clone();
        *self = next;
        Ok(label)
    }

    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        let p = self
            .profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or("找不到该档案")?;
        let mut next = self.clone();
        next.profiles.retain(|p| p.id != id);
        if next.active_id == id {
            next.active_id.clear();
        }
        let keys = [p.cookie_cred_key(), p.jwt_cred_key()];
        config::with_credential_rollback(&[&keys[0], &keys[1]], || {
            for key in &keys {
                crate::cred_store::delete_secret(&config::cred_target(key))?;
            }
            next.save()
        })?;
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_profile_is_preserved_and_never_applied_as_empty() {
        let mut p = CredentialProfile {
            cookie_enc: "dpapi:!".into(),
            jwt_enc: "dpapi:!".into(),
            ..Default::default()
        };
        assert!(!p.migrate_to_cred_store());
        assert_eq!(p.cookie_enc, "dpapi:!");
        assert_eq!(p.jwt_enc, "dpapi:!");
        let mut cfg = config::AppConfig::default();
        cfg.app_auth.jwt_user = "previous".into();
        assert!(p.apply_to(&mut cfg).is_err());
        assert_eq!(cfg.app_auth.jwt_user, "previous");
    }

    #[test]
    fn rapid_creations_do_not_share_credential_keys() {
        let mut store = ProfileStore::default();
        for _ in 0..32 {
            let id = store.next_id();
            assert!(store.profiles.iter().all(|p| p.id != id));
            store.profiles.push(CredentialProfile {
                id,
                ..Default::default()
            });
        }
    }

    #[test]
    fn profile_dpapi_roundtrip() {
        let _tg = crate::cred_store::test_serial_guard();
        let uid = format!(
            "test_prof_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let mut p = CredentialProfile {
            id: uid,
            label: "测试号".into(),
            ..Default::default()
        };
        p.set_cookie("_jdb_session=abc123").unwrap();
        p.set_jwt("jwt.token.here").unwrap();
        assert!(!p.cookie_enc.contains("abc123"));
        assert_eq!(p.cookie(), "_jdb_session=abc123");
        assert_eq!(p.jwt(), "jwt.token.here");
        if crate::config::cred_store_supported() {
            assert!(p.cookie_enc.is_empty() && p.jwt_enc.is_empty());
        }
        let _ = crate::cred_store::delete_secret(&crate::config::cred_target(&p.cookie_cred_key()));
        let _ = crate::cred_store::delete_secret(&crate::config::cred_target(&p.jwt_cred_key()));
    }
}
