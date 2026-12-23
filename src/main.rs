#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod data;
mod sync;
use chrono::{Datelike, TimeZone};
use data::*;
use dioxus::desktop::{Config, LogicalSize, WindowBuilder};
use dioxus::prelude::*;
use std::collections::BTreeMap;

fn main() {
    let window = WindowBuilder::new().with_title("AA Service Notes").with_inner_size(LogicalSize::new(1040.0, 760.0));
    LaunchBuilder::desktop().with_cfg(Config::new().with_window(window).with_menu(None)).launch(app);
}

fn ask(text: &str) -> bool {
    rfd::MessageDialog::new().set_description(text).set_buttons(rfd::MessageButtons::YesNo).show() == rfd::MessageDialogResult::Yes
}

fn commit(mut jobs: Signal<Vec<Job>>, f: impl FnOnce(&mut Vec<Job>)) {
    f(&mut jobs.write());
    save(&jobs.read());
}

fn app() -> Element {
    let mut jobs = use_signal(load);
    let mut tab = use_signal(|| 0u8); // 0 servisan, 1 dikembalikan, 2 rekap
    let mut cari = use_signal(String::new);
    let mut form = use_signal(|| None::<Job>);
    let akun = use_signal(sync::muat);
    let status = use_signal(String::new);
    let paksa = use_signal(|| false);
    let mut buka_akun = use_signal(|| false);
    use_future(move || sinkron_otomatis(jobs, akun, status, paksa));

    let q = cari().to_lowercase();
    let mut rows: Vec<Job> = jobs.read().iter().filter(|j| j.del == 0).filter(|j| {
        let cocok = format!("{} {} {} {} {}", j.nama, j.hp, j.dev, j.kel, j.nota()).to_lowercase().contains(&q);
        cocok && match tab() { 1 => j.st >= 4, _ => !q.is_empty() || j.st < 3 }
    }).cloned().collect();
    rows.sort_by_key(|j| (std::cmp::Reverse(j.pri), std::cmp::Reverse(j.t)));

    let backup = move |_: MouseEvent| {
        if let Some(p) = rfd::FileDialog::new().set_file_name("backup-servis.json").save_file() {
            if let Err(e) = write(p, &jobs.read()) { rfd::MessageDialog::new().set_description(e.to_string()).show(); }
        }
    };
    let pulihkan = move |_: MouseEvent| {
        let Some(p) = rfd::FileDialog::new().add_filter("Backup", &["json"]).pick_file() else { return };
        match std::fs::read_to_string(p).ok().and_then(|s| parse(&s)) {
            Some(d) if ask(&format!("Ganti semua data dengan isi backup ({} catatan)?", d.len())) => commit(jobs, |v| {
                // tandai baru, supaya isi backup tidak langsung ditimpa data cloud
                let t = now();
                *v = d;
                for j in v.iter_mut() { j.u = t; }
            }),
            Some(_) => {}
            None => { rfd::MessageDialog::new().set_description("File backup tidak valid.").show(); }
        }
    };

    rsx! {
        style { {include_str!("style.css")} }
        aside {
            h1 { "AA" span { "Service Notes" } }
            for (i, nama) in ["Servisan", "Dikembalikan", "Rekap"].into_iter().enumerate() {
                button { class: if tab() == i as u8 { "nav on" } else { "nav" }, onclick: move |_| tab.set(i as u8), "{nama}" }
            }
            div { class: "bawah",
                button { class: "nav", onclick: move |_| buka_akun.set(true), "Akun & Sinkron" }
                if akun().is_some() { small { "{status}" } }
                button { class: "nav", onclick: backup, "Backup data" }
                button { class: "nav", onclick: pulihkan, "Pulihkan data" }
            }
        }
        main {
            if tab() == 2 { Rekap { jobs } } else {
                header {
                    input { placeholder: "Cari nama, perangkat, atau no. nota", value: "{cari}", oninput: move |e| cari.set(e.value()) }
                    button { class: "utama", onclick: move |_| form.set(Some(Job::default())), "Servisan baru" }
                }
                if rows.is_empty() { p { class: "kosong", "Belum ada catatan di sini." } }
              for j in rows { Kartu { key: "{j.id}", j: j.clone(), jobs, form } }
            }
        }
        if form().is_some() { Formulir { jobs, form } }
        if buka_akun() { DialogAkun { akun, status, paksa, buka: buka_akun } }
    }
}

/// Cek perubahan lokal tiap 2 detik, dan ambil data cloud tiap 30 detik.
async fn sinkron_otomatis(mut jobs: Signal<Vec<Job>>, mut akun: Signal<Option<sync::Akun>>, mut status: Signal<String>, mut paksa: Signal<bool>) {
    let mut terakhir: Option<std::time::Instant> = None;
    let mut dicek = String::new();
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let sekarang = akun.peek().clone();
        let Some(mut a) = sekarang else { terakhir = None; continue };
        let lokal = sync::kemas(&jobs.peek());
        let waktunya = terakhir.map_or(true, |t| t.elapsed().as_secs() >= 30);
        if !(waktunya || lokal != dicek || *paksa.peek()) { continue; }
        paksa.set(false);
        terakhir = Some(std::time::Instant::now());
        dicek = lokal;
        status.set("Menyinkron…".into());

        let hasil = match sync::ambil(&mut a).await {
            Ok((cloud, versi)) => {
                // sudah keluar atau ganti akun selagi menunggu
                if akun.peek().as_ref().map_or(true, |x| x.uid != a.uid) { continue; }
                let isi_cloud = sync::kemas(&cloud);
                let mut baru = jobs.peek().clone();
                sync::gabung(&mut baru, cloud);
                if *jobs.peek() != baru { commit(jobs, |v| *v = baru); }
                dicek = sync::kemas(&jobs.peek());
                if dicek != isi_cloud { sync::kirim(&mut a, &dicek, versi).await } else { Ok(()) }
            }
            Err(e) => Err(e),
        };

        if akun.peek().as_ref().map_or(true, |x| x.uid != a.uid) { continue; }
        if akun.peek().as_ref() != Some(&a) {
            sync::simpan(&a);
            akun.set(Some(a));
        }
        status.set(match hasil {
            Ok(()) => format!("Tersinkron {}", chrono::Local::now().format("%H:%M")),
            Err(e) => format!("Gagal: {e}"),
        });
    }
}

#[component]
fn DialogAkun(akun: Signal<Option<sync::Akun>>, status: Signal<String>, paksa: Signal<bool>, buka: Signal<bool>) -> Element {
    let mut key = use_signal(String::new);
    let mut pid = use_signal(String::new);
    let mut email = use_signal(String::new);
    let mut pw = use_signal(String::new);
    let mut info = use_signal(String::new);

    let mut proses = move |daftar: bool| {
        let (k, p, e, s) = (key().trim().to_string(), pid().trim().to_string(), email().trim().to_string(), pw());
        if k.is_empty() || p.is_empty() || e.is_empty() || s.is_empty() {
            info.set("Isi semua kolom dulu.".into());
            return;
        }
        info.set("Memproses…".into());
        spawn(async move {
            match sync::masuk(k, p, e, s, daftar).await {
                Ok(a) => {
                    sync::simpan(&a);
                    akun.set(Some(a));
                    paksa.set(true);
                    pw.set(String::new());
                    info.set(String::new());
                }
                Err(e) => info.set(format!("Gagal: {e}")),
            }
        });
    };

    rsx! {
        div { class: "tirai",
            div { class: "lembar",
                h2 { "Akun & Sinkron" }
                if let Some(a) = akun() {
                    p { "Masuk sebagai {a.email}" }
                    p { class: "dev", "{status}" }
                    div { class: "aksi",
                        button { class: "bahaya", onclick: move |_| if ask("Keluar dari akun? Data di perangkat ini tetap ada.") { sync::keluar(); akun.set(None); }, "Keluar" }
                        button { class: "utama", onclick: move |_| paksa.set(true), "Sinkron sekarang" }
                    }
                } else {
                    p { class: "dev", "Kode kunci dan pola tidak ikut disinkron." }
                    Isian { label: "Firebase API key", value: key(), set: move |s| key.set(s) }
                    Isian { label: "Firebase Project ID", value: pid(), set: move |s| pid.set(s) }
                    Isian { label: "Email", jenis: "email", value: email(), set: move |s| email.set(s) }
                    Isian { label: "Password (min. 6 karakter)", jenis: "password", value: pw(), set: move |s| pw.set(s) }
                    p { class: "dev", "{info}" }
                    div { class: "aksi",
                        button { onclick: move |_| proses(true), "Daftar baru" }
                        button { class: "utama", onclick: move |_| proses(false), "Masuk" }
                    }
                }
                div { class: "aksi",
                    button { onclick: move |_| buka.set(false), "Tutup" }
                }
            }
        }
    }
}

#[component]
fn Kartu(j: Job, jobs: Signal<Vec<Job>>, form: Signal<Option<Job>>) -> Element {
    let id = j.id.clone();
    let ubah = use_callback(move |st: u8| commit(jobs, |v| {
        if let Some(x) = v.iter_mut().find(|x| x.id == id) { x.set_status(st) }
    }));
    let lanjut = match j.st { 0 => Some((1, "Mulai kerjakan")), 1 => Some((2, "Tandai selesai")), 2 => Some((3, "Sudah diambil")), 4 => Some((5, "Sudah dikembalikan")), _ => None };
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let telat = !j.due.is_empty() && j.st < 2 && j.due < today;
    let edit = j.clone();
    let hapus = j.clone();
    rsx! {
        article {
            div { class: "no", "{j.nota()}" }
            div { class: "isi",
                h2 { "{j.nama}" if j.pri == 1 { em { "urgent" } } }
                p { class: "dev", "{j.dev}" }
                p { "{j.kel}" }
                if !j.cat.is_empty() { p { class: "dev", "Catatan: {j.cat}" } }
                if !j.alasan.is_empty() { p { class: "dev", "Alasan: {j.alasan}" } }
                if !j.kode.is_empty() || !j.pola.is_empty() {
                    details { summary { "Kunci perangkat" } "Kode: {j.kode}  Pola: {j.pola:?}" }
                }
                div { class: "aksi",
                    if let Some((st, teks)) = lanjut { button { class: "utama", onclick: move |_| ubah(st), "{teks}" } }
                    if !j.hp.is_empty() { a { href: j.wa_link(), "WhatsApp" } }
                    button { onclick: move |_| form.set(Some(edit.clone())), "Ubah" }
                    if j.st < 2 { button { onclick: move |_| if ask("Tidak bisa dikerjakan?") { ubah(4) }, "Tidak bisa" } }
                    button { class: "bahaya", onclick: move |_| if ask(&format!("Hapus servisan {}?", hapus.nama)) {
                        commit(jobs, |v| if let Some(x) = v.iter_mut().find(|x| x.id == hapus.id) {
                            *x = Job { id: x.id.clone(), no: x.no, t: x.t, st: 3, del: 1, u: now(), ..Job::default() };
                        })
                    }, "Hapus" }
                }
            }
            div { class: "kanan",
                span { class: "status s{j.st}", "{STATUS[j.st.min(5) as usize]}" }
                b { "{rp(j.biaya)}" }
                if j.dp > 0 { small { "DP {rp(j.dp)}" } }
                if !j.due.is_empty() { small { class: if telat { "telat" } else { "" }, "Janji {j.due}" } }
            }
        }
    }
}

#[component]
fn Isian(label: String, value: String, #[props(default = "text".to_string())] jenis: String, set: EventHandler<String>) -> Element {
    rsx! { label { "{label}" input { r#type: "{jenis}", value: "{value}", oninput: move |e| set.call(e.value()) } } }
}

#[component]
fn Formulir(jobs: Signal<Vec<Job>>, form: Signal<Option<Job>>) -> Element {
    let Some(f) = form() else { return rsx! {} };
    let angka = |s: String| s.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0);
    let mut edit = move |g: Box<dyn FnOnce(&mut Job)>| { if let Some(j) = form.write().as_mut() { g(j) } };
    let pola: String = f.pola.iter().map(u8::to_string).collect();
    let simpan = move |_: MouseEvent| {
        let Some(mut j) = form() else { return };
        if j.nama.trim().is_empty() || j.dev.trim().is_empty() {
            rfd::MessageDialog::new().set_description("Isi nama pelanggan dan perangkat dulu.").show();
            return;
        }
        j.set_status(j.st);
        commit(jobs, |v| match v.iter().position(|x| x.id == j.id) {
            Some(i) => v[i] = j,
            None => {
                j.t = now();
                j.id = format!("j{}", j.t);
                j.no = v.iter().map(|x| x.no).max().unwrap_or(0) + 1;
                v.push(j);
            }
        });
        form.set(None);
    };
    rsx! {
        div { class: "tirai",
            div { class: "lembar",
                h2 { if f.id.is_empty() { "Servisan baru" } else { "Ubah {f.nota()}" } }
                Isian { label: "Nama pelanggan", value: f.nama.clone(), set: move |s| edit(Box::new(|j| j.nama = s)) }
                Isian { label: "Nomor WhatsApp", value: f.hp.clone(), set: move |s| edit(Box::new(|j| j.hp = s)) }
                Isian { label: "Perangkat", value: f.dev.clone(), set: move |s| edit(Box::new(|j| j.dev = s)) }
                Isian { label: "Keluhan", value: f.kel.clone(), set: move |s| edit(Box::new(|j| j.kel = s)) }
                Isian { label: "Biaya (Rp)", value: f.biaya.to_string(), set: move |s| { let n = angka(s); edit(Box::new(move |j| j.biaya = n)) } }
                Isian { label: "DP (Rp)", value: f.dp.to_string(), set: move |s| { let n = angka(s); edit(Box::new(move |j| j.dp = n)) } }
                Isian { label: "Kode / PIN", value: f.kode.clone(), set: move |s| edit(Box::new(|j| j.kode = s)) }
                Isian { label: "Pola (urutan titik 1–9)", value: pola, set: move |s: String| edit(Box::new(move |j| j.pola = s.bytes().filter(|b| (b'1'..=b'9').contains(b)).map(|b| b - b'0').collect())) }
                Isian { label: "Tenggat", jenis: "date", value: f.due.clone(), set: move |s| edit(Box::new(|j| j.due = s)) }
                Isian { label: "Catatan teknisi", value: f.cat.clone(), set: move |s| edit(Box::new(|j| j.cat = s)) }
                label { class: "cek",
                    input { r#type: "checkbox", checked: f.pri == 1, onchange: move |e| { let p = e.checked() as u8; edit(Box::new(move |j| j.pri = p)) } }
                    "Urgent"
                }
                div { class: "aksi",
                    button { onclick: move |_| form.set(None), "Batal" }
                    button { class: "utama", onclick: simpan, "Simpan" }
                }
            }
        }
    }
}

#[component]
fn Rekap(jobs: Signal<Vec<Job>>) -> Element {
    let mut bulan: BTreeMap<(i32, u32), (u64, u32)> = BTreeMap::new();
    for j in jobs.read().iter().filter(|j| j.del == 0 && j.st == 3) {
        if let Some(d) = chrono::Local.timestamp_millis_opt(j.took.or(j.done).unwrap_or(j.t)).single() {
            let e = bulan.entry((d.year(), d.month())).or_default();
            e.0 += j.biaya;
            e.1 += 1;
        }
    }
    let total: u64 = bulan.values().map(|v| v.0).sum();
    rsx! {
        h2 { "Rekap pendapatan" }
        p { class: "total", "{rp(total)}" }
        table {
            for ((th, bl), (uang, n)) in bulan.into_iter().rev() {
                tr { td { "{bl:02}/{th}" } td { "{n} servisan" } td { "{rp(uang)}" } }
            }
        }
    }
}
