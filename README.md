# CsvKu Wasm — Interactive CSV Viewer

Pembaca file CSV interaktif berbentuk single landing page berbasis **Rust + WebAssembly (`wasm-pack`)**, berjalan 100% di sisi klien tanpa backend.

## Fitur Utama
- **Parsing cepat di memori Wasm**: Mendeteksi otomatis delimiter koma (`,`) dan titik koma (`;`), menghapus UTF-8 BOM, dan aman terhadap karakter non-UTF-8 serta baris tidak rata.
- **DOM super ringan**: Hanya baris pada halaman aktif (`25`, `50`, atau `100`) yang dirender ke DOM.
- **Pencarian real-time**: Case-insensitive di semua kolom dengan debounce ringan dan pintasan keyboard `/`.
- **Sorting cerdas**: Klik header kolom untuk ASC/DESC dengan deteksi otomatis kolom angka vs teks (sel kosong selalu di bagian akhir).
- **Export Filtered CSV**: Unduh ulang hanya baris yang sedang terfilter (beserta header dan delimiter asli).
- **Tema Dark-Teal & Cornsilk**: `#0c1618` (background), `#004643` (surface/panel/header), `#faf4d3` (teks & aksen).

## Struktur Project
```text
csvku-app/
├── Cargo.toml        # Konfigurasi crate Rust (cdylib + release opt)
├── src/
│   └── lib.rs        # Struct CsvEngine (wasm-bindgen)
├── pkg/              # Hasil build wasm-pack (WAJIB di-commit ke Git)
├── index.html        # Single landing page (HTML5 + Vanilla JS + Tailwind CDN)
├── vercel.json       # Header MIME & cache untuk file *.wasm
└── .gitignore        # Ignore target/, biarkan pkg/ tetap ter-track Git
```

## Cara Build Wasm (Lokal)

1. Pasang Rust & target WebAssembly jika belum ada:
   ```bash
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   rustup target add wasm32-unknown-unknown
   cargo install wasm-pack
   ```

2. Build modul Wasm ke folder `pkg/`:
   ```bash
   wasm-pack build --target web --release
   rm -f pkg/.gitignore
   ```
   Perintah ini menghasilkan `./pkg/csv_viewer_wasm.js`, `./pkg/csv_viewer_wasm_bg.wasm`, dan file pendukung lainnya. Menghapus `pkg/.gitignore` penting karena `wasm-pack` secara default membuatnya berisi `*` (yang akan mencegah folder `pkg/` ikut ter-commit ke Git).

3. (Opsional) Jalankan unit test Rust:
   ```bash
   cargo test
   ```

## Menjalankan Secara Lokal

Browser memblokir ES Modules & WebAssembly jika dibuka langsung via `file://`. Jalankan static server lokal, misalnya:

```bash
python3 -m http.server 8080
```

Lalu buka `http://localhost:8080`.

## Deploy ke Vercel

> **Penting:** Folder `pkg/` **harus ikut di-commit ke Git** (jangan dimasukkan ke `.gitignore`) agar Vercel bisa langsung men-deploy aplikasi sebagai static site tanpa perlu meng-compile Rust di server Vercel.

1. Pastikan sudah menjalankan `wasm-pack build --target web --release` dan folder `pkg/` sudah berisi `csv_viewer_wasm.js` dan `csv_viewer_wasm_bg.wasm`.
2. Commit & push seluruh project termasuk `pkg/` ke repository Git.
3. Hubungkan repository ke Vercel (tanpa build command khusus — biarkan default static site).
4. `vercel.json` otomatis mengatur:
   - `Content-Type: application/wasm` untuk semua file `*.wasm`
   - `Cache-Control: public, max-age=31536000, immutable` agar asset `.wasm` cepat dimuat ulang.
   - *(Catatan: jika Anda memperbarui file `.wasm` di kemudian hari tanpa mengganti nama file, pertimbangkan menambahkan query string versi pada import JS atau menyesuaikan `max-age`.)*
