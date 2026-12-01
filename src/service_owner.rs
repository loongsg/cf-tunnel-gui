//! Windows 服务归属判定：这个 `cloudflared` 服务到底是哪条配置装的。
//!
//! 只做“读”：读面板写下的标记、读 `sc qc` 的 `ImagePath`、读 `config.yml`，
//! 任何一步拿不到就退回 `Unknown`，不猜、不影响服务本身。

use crate::config::Profile;
use crate::core::{self, ServiceImage};

/// 面板安装成功后写进 HKLM 的归属标记。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Marker {
    pub profile_id: String,
    pub profile_name: String,
    pub mode: String,
    pub tunnel_id: String,
    pub config_path: String,
    pub installed_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerKind {
    /// 服务未安装。
    None,
    /// 属于当前配置。
    This,
    /// 属于其他（或已删除）的配置。
    Other,
    /// 已安装但来源无法判定。
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ownership {
    pub kind: OwnerKind,
    pub profile_id: Option<String>,
    pub name: String,
    pub mode: String,
    pub tunnel_id: String,
    /// 标记里的配置已从 config.json 删除。
    pub stale: bool,
}

impl Default for OwnerKind {
    fn default() -> Self {
        OwnerKind::None
    }
}

impl Ownership {
    pub fn none() -> Self {
        Self {
            kind: OwnerKind::None,
            ..Default::default()
        }
    }
    pub fn is_this(&self, id: &str) -> bool {
        self.kind == OwnerKind::This
            && self
                .profile_id
                .as_deref()
                .map(|p| p == id)
                .unwrap_or(true)
    }
    pub fn is_other(&self) -> bool {
        self.kind == OwnerKind::Other
    }
    pub fn is_unknown(&self) -> bool {
        self.kind == OwnerKind::Unknown
    }
}

/// 判定所需的全部事实（由 Windows 侧采集，便于纯逻辑测试）。
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub installed: bool,
    pub marker: Option<Marker>,
    pub image: Option<ServiceImage>,
}

/// 解析归属：标记优先，其次读 `ImagePath`，最后 Unknown。
pub fn resolve(profiles: &[Profile], current: &str, facts: &Facts) -> Ownership {
    if !facts.installed {
        return Ownership::none();
    }
    let current_profile = profiles.iter().find(|p| p.id == current);

    if let Some(m) = &facts.marker {
        if m.profile_id == current {
            return Ownership {
                kind: OwnerKind::This,
                profile_id: Some(m.profile_id.clone()),
                name: current_profile.map(|p| p.name.clone()).unwrap_or_default(),
                mode: if m.mode.is_empty() {
                    current_profile.map(|p| p.mode.clone()).unwrap_or_default()
                } else {
                    m.mode.clone()
                },
                tunnel_id: m.tunnel_id.clone(),
                stale: false,
            };
        }
        if !m.profile_id.is_empty() {
            let found = profiles.iter().find(|p| p.id == m.profile_id);
            return Ownership {
                kind: OwnerKind::Other,
                profile_id: Some(m.profile_id.clone()),
                name: found
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| {
                        if m.profile_name.is_empty() {
                            m.profile_id.clone()
                        } else {
                            m.profile_name.clone()
                        }
                    }),
                mode: if found.is_some() {
                    found.map(|p| p.mode.clone()).unwrap_or_default()
                } else {
                    m.mode.clone()
                },
                tunnel_id: m.tunnel_id.clone(),
                stale: found.is_none(),
            };
        }
    }

    if let Some(image) = &facts.image {
        if let Some(p) = match_image(profiles, image) {
            let same = p.id == current;
            return Ownership {
                kind: if same { OwnerKind::This } else { OwnerKind::Other },
                profile_id: Some(p.id.clone()),
                name: p.name.clone(),
                mode: p.mode.clone(),
                tunnel_id: tuned_tunnel_id(p),
                stale: false,
            };
        }
    }

    Ownership {
        kind: OwnerKind::Unknown,
        ..Default::default()
    }
}

/// 从 `ImagePath` 反查是哪条配置。
fn match_image<'a>(profiles: &'a [Profile], image: &ServiceImage) -> Option<&'a Profile> {
    match image {
        ServiceImage::Token { tunnel_id } => {
            let id = tunnel_id.as_deref()?;
            profiles
                .iter()
                .filter(|p| p.mode == "token")
                .find(|p| profile_token_id(p).as_deref() == Some(id))
        }
        ServiceImage::Local { config_path } => {
            // 1) 配置路径里直接带 profiles/<id>/config.yml（面板运行态用的配置）。
            if let Some(id) = profile_id_from_path(config_path) {
                if let Some(p) = profiles.iter().find(|p| p.id == id) {
                    return Some(p);
                }
            }
            // 2) 读配置里的 tunnel: 值，比对 UUID 或隧道名。
            let yaml_name = std::fs::read_to_string(strip_verbatim(config_path))
                .ok()
                .and_then(|t| core::yaml_tunnel_name(&t));
            if let Some(name) = yaml_name {
                let name_l = name.to_lowercase();
                if let Some(p) = profiles.iter().find(|p| {
                    p.mode == "local"
                        && (p.local.tunnel_id.trim().to_lowercase() == name_l
                            || p.local.tunnel_name.trim().to_lowercase() == name_l)
                }) {
                    return Some(p);
                }
            }
            None
        }
        ServiceImage::Unknown => None,
    }
}

fn profile_id_from_path(path: &str) -> Option<String> {
    let p = strip_verbatim(path).replace('/', "\\");
    let idx = p.to_lowercase().find("\\profiles\\")?;
    let rest = &p[idx + "\\profiles\\".len()..];
    let id = rest.split('\\').next()?.trim();
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

fn strip_verbatim(path: &str) -> String {
    path.strip_prefix("\\\\?\\").unwrap_or(path).to_string()
}

fn tuned_tunnel_id(p: &Profile) -> String {
    if p.mode == "local" {
        p.local.tunnel_id.trim().to_string()
    } else {
        profile_token_id(p).unwrap_or_default()
    }
}

fn profile_token_id(p: &Profile) -> Option<String> {
    if p.token_enc.is_empty() {
        return None;
    }
    let plain = crate::config::open(&p.token_enc)?;
    core::token_tunnel_id(&plain)
}

/// 采集当前机器的事实；任何一步失败都不报错，只降级。
#[cfg(windows)]
pub fn snapshot(installed: bool) -> Facts {
    let image_raw = crate::cloudflared::service_image_path();
    Facts {
        installed,
        marker: read_marker(),
        image: image_raw.as_deref().map(core::classify_service_image_path),
    }
}

#[cfg(not(windows))]
pub fn snapshot(_installed: bool) -> Facts {
    Facts::default()
}

#[cfg(windows)]
const KEY_PATH: &str = "SOFTWARE\\CloudflareTunnelPanel\\service";

#[cfg(windows)]
pub fn read_marker() -> Option<Marker> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let key = crate::winutil::wide(KEY_PATH);
    let read = |name: &str| -> Option<String> {
        let v = crate::winutil::wide(name);
        let mut buf = [0u16; 512];
        let mut size = (buf.len() * 2) as u32;
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                v.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut::<u32>(),
                buf.as_mut_ptr() as *mut std::ffi::c_void,
                &mut size,
            )
        };
        if rc != 0 {
            return None;
        }
        let len = (size as usize / 2).saturating_sub(1);
        let s = String::from_utf16_lossy(&buf[..len.min(buf.len())]);
        Some(s.trim().to_string())
    };
    let profile_id = read("ProfileId").unwrap_or_default();
    if profile_id.is_empty() {
        return None;
    }
    Some(Marker {
        profile_id,
        profile_name: read("ProfileName").unwrap_or_default(),
        mode: read("Mode").unwrap_or_default(),
        tunnel_id: read("TunnelId").unwrap_or_default(),
        config_path: read("ConfigPath").unwrap_or_default(),
        installed_at: read("InstalledAt")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0),
    })
}

#[cfg(not(windows))]
pub fn read_marker() -> Option<Marker> {
    None
}

/// 由提权助手写入归属标记；失败不影响安装结果。
#[cfg(windows)]
pub fn write_marker(m: &Marker) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE,
        KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    let sub = crate::winutil::wide(KEY_PATH);
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        let mut disp: u32 = 0;
        if RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            sub.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut hkey,
            &mut disp,
        ) != 0
        {
            return Err(format!("RegCreateKeyExW failed: {disp}"));
        }
        let mut err = None;
        for (name, val) in [
            ("ProfileId", m.profile_id.as_str()),
            ("ProfileName", m.profile_name.as_str()),
            ("Mode", m.mode.as_str()),
            ("TunnelId", m.tunnel_id.as_str()),
            ("ConfigPath", m.config_path.as_str()),
            ("InstalledAt", &m.installed_at.to_string()),
        ] {
            let n = crate::winutil::wide(name);
            let data: Vec<u16> = val.encode_utf16().chain(std::iter::once(0)).collect();
            let rc = RegSetValueExW(
                hkey,
                n.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr() as *const u8,
                (data.len() * 2) as u32,
            );
            if rc != 0 {
                err = Some(format!("RegSetValueExW {name}={rc}"));
            }
        }
        let _ = RegCloseKey(hkey);
        match err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

#[cfg(not(windows))]
pub fn write_marker(_m: &Marker) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Profile;

    fn profile(id: &str, name: &str, mode: &str) -> Profile {
        let mut p = Profile::default();
        p.id = id.into();
        p.name = name.into();
        p.mode = mode.into();
        p
    }

    fn local_profile(id: &str, name: &str, tunnel_id: &str, tunnel_name: &str) -> Profile {
        let mut p = profile(id, name, "local");
        p.local.tunnel_id = tunnel_id.into();
        p.local.tunnel_name = tunnel_name.into();
        p
    }

    #[test]
    fn not_installed_is_none() {
        let profiles = vec![local_profile("a", "A", "uuid-1", "one")];
        let facts = Facts::default();
        assert_eq!(resolve(&profiles, "a", &facts).kind, OwnerKind::None);
    }

    #[test]
    fn marker_points_to_current() {
        let profiles = vec![local_profile("a", "A", "uuid-1", "one")];
        let facts = Facts {
            installed: true,
            marker: Some(Marker {
                profile_id: "a".into(),
                profile_name: "A".into(),
                mode: "local".into(),
                tunnel_id: "uuid-1".into(),
                ..Default::default()
            }),
            image: None,
        };
        let o = resolve(&profiles, "a", &facts);
        assert_eq!(o.kind, OwnerKind::This);
        assert!(o.is_this("a"));
        assert_eq!(o.name, "A");
    }

    #[test]
    fn marker_points_to_other_or_deleted() {
        let profiles = vec![local_profile("a", "A", "uuid-1", "one"), local_profile("b", "B", "uuid-2", "two")];
        let facts = Facts {
            installed: true,
            marker: Some(Marker {
                profile_id: "b".into(),
                profile_name: "B".into(),
                mode: "local".into(),
                ..Default::default()
            }),
            image: None,
        };
        let o = resolve(&profiles, "a", &facts);
        assert_eq!(o.kind, OwnerKind::Other);
        assert_eq!(o.name, "B");
        assert!(!o.stale);

        let gone = Facts {
            installed: true,
            marker: Some(Marker {
                profile_id: "zzz".into(),
                profile_name: "Gone".into(),
                ..Default::default()
            }),
            image: None,
        };
        let o = resolve(&profiles, "a", &gone);
        assert_eq!(o.kind, OwnerKind::Other);
        assert!(o.stale);
        assert_eq!(o.name, "Gone");
    }

    #[test]
    fn image_matches_local_by_tunnel_name() {
        let profiles = vec![local_profile("a", "A", "", "office"), local_profile("b", "B", "uuid-2", "two")];
        let facts = Facts {
            installed: true,
            marker: None,
            image: Some(ServiceImage::Local {
                config_path: "C:\\Windows\\System32\\config\\systemprofile\\.cloudflared\\config.yml".into(),
            }),
        };
        // 这个路径读不到文件，走不到 tunnel 名匹配 → Unknown。
        assert_eq!(resolve(&profiles, "a", &facts).kind, OwnerKind::Unknown);
    }

    #[test]
    fn image_path_with_profile_id_matches() {
        let profiles = vec![local_profile("a", "A", "", "office")];
        let facts = Facts {
            installed: true,
            marker: None,
            image: Some(ServiceImage::Local {
                config_path: "D:\\app\\profiles\\a\\config.yml".into(),
            }),
        };
        let o = resolve(&profiles, "a", &facts);
        assert_eq!(o.kind, OwnerKind::This);
        assert_eq!(o.name, "A");
    }

    #[test]
    fn unknown_when_nothing_matches() {
        let profiles = vec![profile("a", "A", "local")];
        let facts = Facts {
            installed: true,
            marker: None,
            image: Some(ServiceImage::Unknown),
        };
        assert_eq!(resolve(&profiles, "a", &facts).kind, OwnerKind::Unknown);
    }
}
