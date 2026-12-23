use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

pub const STATUS: [&str; 6] = ["Masuk", "Dikerjakan", "Selesai", "Sudah diambil", "Harus dikembalikan", "Sudah dikembalikan"];

/// Nama field sama dengan aplikasi lama, supaya file backup lama bisa dipulihkan.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Job {
    pub id: String, pub no: u32, pub t: i64, pub u: i64,
    pub nama: String, pub hp: String, pub dev: String, pub kel: String, pub cat: String,
    pub biaya: u64, pub dp: u64, pub st: u8, pub pri: u8, pub due: String,
    pub kode: String, pub pola: Vec<u8>, pub alasan: String,
    pub done: Option<i64>, pub took: Option<i64>, pub del: u8,
    /// Field yang belum dikenal aplikasi ini ikut disimpan, tidak dibuang saat sinkron.
    #[serde(flatten)]
    pub lain: serde_json::Map<String, serde_json::Value>,
}

impl Job {
    pub fn nota(&self) -> String { format!("SV-{:04}", self.no) }

    pub fn set_status(&mut self, st: u8) {
        let now = now();
        if st == 2 || st == 3 { self.done.get_or_insert(now); } else { self.done = None; }
        if st == 3 { self.took.get_or_insert(now); } else { self.took = None; }
        // kunci perangkat tidak disimpan setelah perangkat keluar
        if st == 3 || st == 5 { self.kode.clear(); self.pola.clear(); }
        self.st = st;
        self.u = now;
    }

    pub fn wa_link(&self) -> String {
        let mut n: String = self.hp.chars().filter(char::is_ascii_digit).collect();
        if let Some(rest) = n.strip_prefix('0') { n = format!("62{rest}"); }
        let isi = match self.st {
            0 => "sudah kami terima untuk diservis".to_string(),
            1 => "sedang kami kerjakan".to_string(),
            2 => format!("sudah selesai. Sisa pembayaran {}", rp(self.biaya.saturating_sub(self.dp))),
            4 => "mohon maaf tidak bisa kami perbaiki, silakan diambil kembali".to_string(),
            _ => "sudah kami serahkan. Terima kasih".to_string(),
        };
        let pesan = format!("Halo {}, {} kamu {} ({}).", self.nama, self.dev, isi, self.nota());
        format!("https://wa.me/{n}?text={}", urlencoding::encode(&pesan))
    }
}

pub fn now() -> i64 { chrono::Local::now().timestamp_millis() }

pub fn rp(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 { out.push('.'); }
        out.push(c);
    }
    format!("Rp{out}")
}

pub fn path() -> PathBuf {
    dirs::data_dir().unwrap_or_default().join("aa-service-notes-rs").join("servis.json")
}

pub fn parse(s: &str) -> Option<Vec<Job>> { serde_json::from_str(s).ok() }

pub fn load() -> Vec<Job> {
    let Ok(s) = fs::read_to_string(path()) else { return vec![] };
    parse(&s).unwrap_or_else(|| {
        // file rusak: simpan salinannya, jangan ditimpa diam-diam
        let _ = fs::copy(path(), path().with_extension("rusak.json"));
        vec![]
    })
}

pub fn write(p: PathBuf, jobs: &[Job]) -> std::io::Result<()> {
    if let Some(dir) = p.parent() { fs::create_dir_all(dir)?; }
    let tmp = p.with_extension("tmp");
    fs::write(&tmp, serde_json::to_string(jobs)?)?;
    fs::rename(tmp, p)
}

pub fn save(jobs: &[Job]) {
    if let Err(e) = write(path(), jobs) {
        rfd::MessageDialog::new().set_description(format!("Data gagal disimpan: {e}")).show();
    }
}
