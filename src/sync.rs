//! Sinkron Firebase (Auth + Firestore REST), satu format dengan versi HTML.
//! Dokumen: users/{uid}, field `data` = JSON daftar servisan tanpa kode/pola.
//! Field `debts` milik versi HTML tidak disentuh.
use crate::data::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Akun {
    pub key: String, pub pid: String, pub email: String, pub uid: String,
    pub refresh: String, pub id: String, pub exp: i64,
}

fn file() -> std::path::PathBuf { path().with_file_name("akun.json") }

pub fn muat() -> Option<Akun> {
    serde_json::from_str(&std::fs::read_to_string(file()).ok()?).ok()
}

pub fn simpan(a: &Akun) {
    let p = file();
    if let Some(dir) = p.parent() { let _ = std::fs::create_dir_all(dir); }
    let _ = std::fs::write(p, serde_json::to_string(a).unwrap_or_default());
}

pub fn keluar() { let _ = std::fs::remove_file(file()); }

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build().map_err(|e| e.to_string())
}

fn offline(_: reqwest::Error) -> String { "tidak ada internet".into() }

fn pesan(v: &Value) -> String {
    let m = v["error"]["message"].as_str().unwrap_or("Terjadi kesalahan");
    let t = [
        ("EMAIL_EXISTS", "Email sudah terdaftar, pakai Masuk."),
        ("INVALID_LOGIN_CREDENTIALS", "Email atau password salah."),
        ("WEAK_PASSWORD", "Password minimal 6 karakter."),
        ("INVALID_EMAIL", "Format email salah."),
        ("OPERATION_NOT_ALLOWED", "Aktifkan Email/Password di Firebase Authentication."),
    ];
    t.iter().find(|(k, _)| m.starts_with(k)).map(|(_, v)| v.to_string()).unwrap_or_else(|| m.to_string())
}

pub async fn masuk(key: String, pid: String, email: String, pw: String, daftar: bool) -> Result<Akun, String> {
    let aksi = if daftar { "signUp" } else { "signInWithPassword" };
    let r = client()?
        .post(format!("https://identitytoolkit.googleapis.com/v1/accounts:{aksi}"))
        .query(&[("key", &key)])
        .json(&json!({ "email": email, "password": pw, "returnSecureToken": true }))
        .send().await.map_err(offline)?;
    let ok = r.status().is_success();
    let v: Value = r.json().await.map_err(offline)?;
    if !ok { return Err(pesan(&v)); }
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let exp = now() + s("expiresIn").parse::<i64>().unwrap_or(0) * 1000;
    Ok(Akun { key, pid, email: s("email"), uid: s("localId"), refresh: s("refreshToken"), id: s("idToken"), exp })
}

async fn token(a: &mut Akun) -> Result<String, String> {
    if !a.id.is_empty() && a.exp > now() + 60_000 { return Ok(a.id.clone()); }
    let r = client()?
        .post("https://securetoken.googleapis.com/v1/token")
        .query(&[("key", &a.key)])
        .form(&[("grant_type", "refresh_token"), ("refresh_token", a.refresh.as_str())])
        .send().await.map_err(offline)?;
    let ok = r.status().is_success();
    let v: Value = r.json().await.map_err(offline)?;
    if !ok { return Err(pesan(&v)); }
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    a.id = s("id_token");
    a.refresh = s("refresh_token");
    a.exp = now() + s("expires_in").parse::<i64>().unwrap_or(0) * 1000;
    Ok(a.id.clone())
}

fn url(a: &Akun) -> String {
    format!("https://firestore.googleapis.com/v1/projects/{}/databases/(default)/documents/users/{}", urlencoding::encode(&a.pid), a.uid)
}

/// Isi cloud dan waktu ubahnya. `None` = dokumen belum ada.
pub async fn ambil(a: &mut Akun) -> Result<(Vec<Job>, Option<String>), String> {
    let tk = token(a).await?;
    let r = client()?.get(url(a)).bearer_auth(tk).send().await.map_err(offline)?;
    if r.status().as_u16() == 404 { return Ok((vec![], None)); }
    if !r.status().is_success() { return Err(format!("Baca gagal ({}). Cek aturan Firestore.", r.status())); }
    let v: Value = r.json().await.map_err(offline)?;
    // data cloud yang tidak terbaca tidak boleh ditimpa
    let jobs = match v["fields"]["data"]["stringValue"].as_str() {
        Some(s) => parse(s).ok_or("Data cloud tidak terbaca.")?,
        None => vec![],
    };
    Ok((jobs, v["updateTime"].as_str().map(String::from)))
}

/// Ditolak kalau dokumen sudah diubah perangkat lain sejak `ambil`.
pub async fn kirim(a: &mut Akun, data: &str, versi: Option<String>) -> Result<(), String> {
    let tk = token(a).await?;
    let syarat = match versi {
        Some(t) => ("currentDocument.updateTime", t),
        None => ("currentDocument.exists", "false".to_string()),
    };
    let r = client()?
        .patch(url(a)).bearer_auth(tk)
        .query(&[("updateMask.fieldPaths", "data")])
        .query(&[syarat])
        .json(&json!({ "fields": { "data": { "stringValue": data } } }))
        .send().await.map_err(offline)?;
    if r.status().is_success() { Ok(()) } else { Err(format!("Tulis gagal ({}).", r.status())) }
}

/// JSON yang dikirim: urut per id, tanpa kunci perangkat.
pub fn kemas(jobs: &[Job]) -> String {
    let mut v: Vec<Job> = jobs.to_vec();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    for j in &mut v { j.kode.clear(); j.pola.clear(); }
    serde_json::to_string(&v).unwrap_or_default()
}

/// Per catatan, yang paling baru diubah menang. Kunci perangkat tetap dari lokal.
pub fn gabung(lokal: &mut Vec<Job>, cloud: Vec<Job>) {
    let waktu = |j: &Job| if j.u != 0 { j.u } else { j.t };
    for mut r in cloud {
        match lokal.iter_mut().find(|l| l.id == r.id) {
            Some(l) if waktu(&r) > waktu(l) => {
                if r.del == 0 && r.st != 3 && r.st != 5 {
                    r.kode = std::mem::take(&mut l.kode);
                    r.pola = std::mem::take(&mut l.pola);
                }
                *l = r;
            }
            Some(_) => {}
            None => lokal.push(r),
        }
    }
}
