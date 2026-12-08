<div align="center">

# (Alt)TabHere

**Birden fazla monitör için Alt+Tab: yalnızca fare imlecinin bulunduğu monitördeki pencereler.**

![Windows 11](https://img.shields.io/badge/Windows-11-0078D4?style=flat-square)
![Rust](https://img.shields.io/badge/Rust-native-B7410E?style=flat-square)
[![MIT](https://img.shields.io/badge/license-MIT-3DA639?style=flat-square)](LICENSE)
![Vibe coded](https://img.shields.io/badge/vibe-coded-8A63D2?style=flat-square)

[English](README.md) · **Türkçe**

<img src="docs/preview.svg" alt="Liste, imlecin bulunduğu monitörde açılır ve yalnızca oradaki pencereleri gösterir" width="760">

</div>

Birden fazla monitörde Windows 11'in Alt+Tab'ı bütün ekranlardaki pencereleri listeler. Windows,
Alt+Tab'ı bulunduğunuz sanal masaüstüyle sınırlayabilir, ama tek bir monitörle sınırlayamaz.
(Alt)TabHere, Alt+Tab ekranının yerine geçer: yalnızca imlecin bulunduğu monitördeki pencereleri
listeler ve listeyi o monitörde açar. İsterseniz Win+D de aynı şekilde çalışır: masaüstünü yalnızca
imlecin bulunduğu monitörde gösterir, diğer ekranlara dokunmaz.

> [!NOTE]
> **Bu proje "vibe coding" ile yapıldı.** Kod, bir yapay zekâ asistanıyla yazıldı. Program
> yönetici izniyle çalıştığı için, güvenmeden önce kodu incelemenizi öneririz.

> [!WARNING]
> **Henüz denenmedi:** farklı çözünürlükler ve ekran ölçekleri, oyunlar ve diğer tam ekran
> uygulamalar. Şimdiye kadar yalnızca 2560×1440 ve 1920×1080 iki monitörü olan tek bir
> bilgisayarda kullanıldı.

## Özellikler

- **Canlı önizleme:** görüntüleri Windows'un kendisi çizer
- **Temanıza uyar:** açık veya koyu mod ve vurgu rengi
- **Yönetici pencerelerinde de çalışır:** örneğin Görev Yöneticisi
- **Hafif:** yaklaşık 330 KB, Alt+Tab'a basana kadar hiçbir şey yapmaz
- **Gizliliğe saygılı:** internete bağlanmaz, veri toplamaz
- **İsteğe bağlı tek monitörde Win+D:** masaüstünü yalnızca imlecin bulunduğu monitörde gösterir
- **İngilizce ve Türkçe**

## Kurulum

1. [Releases](../../releases) sayfasından `AltTabHere-Setup-<sürüm>.exe` dosyasını indirin.
2. Çalıştırın ve yönetici iznini onaylayın.

Kurulum dosyası imzalı olmadığı için Windows "bilinmeyen yayıncı" uyarısı verir. SmartScreen
engellerse **Ek bilgi**, ardından **Yine de çalıştır** seçeneğine tıklayın.

64 bit Windows 11 gerekir.

## Kullanım

| Tuş | İşlev |
|---|---|
| <kbd>Alt</kbd> + <kbd>Tab</kbd> | Sonraki pencere |
| <kbd>Alt</kbd> + <kbd>Shift</kbd> + <kbd>Tab</kbd> | Önceki pencere |
| <kbd>←</kbd> <kbd>→</kbd> <kbd>↑</kbd> <kbd>↓</kbd> | Alt basılıyken seçimi değiştirir |
| Fare | Üzerine gelince seçer, tıklayınca geçer |
| <kbd>Esc</kbd> | Vazgeçer |
| <kbd>Alt</kbd> tuşunu bırakma | Seçili pencereye geçer |

Alt+Tab'a hızlıca basıp bırakırsanız liste açılmadan önceki pencereye geçilir.

Kullandığınız pencere başka bir monitördeyse ilk Alt+Tab, imlecin bulunduğu monitörde en son
kullanılan pencereyi seçer.

Bildirim alanındaki simgeye tıklayarak programı açıp kapatabilir, Windows ile başlatabilir, dili
değiştirebilir veya programdan çıkabilirsiniz.

**Tek monitörde Win+D** varsayılan olarak kapalıdır. Simgeden "Win+D yalnızca bu monitörde"
seçeneğini açın: Win+D bundan sonra yalnızca imlecin bulunduğu monitördeki pencereleri küçültür,
aynı monitörde tekrar basınca geri getirir. Win+M Windows'ta kalır ve yine bütün pencereleri
küçültür.

## Neden yönetici izni istiyor?

Yönetici yetkili bir pencere öndeyken Windows, normal programların tuş vuruşlarını görmesine
izin vermez. Bu izin olmasa o durumda Windows'un kendi Alt+Tab ekranı açılırdı.

- Program `C:\Program Files\AltTabHere` klasörüne kurulur. Normal programlar buradaki dosyaları
  değiştiremez.
- "Windows ile başlat" seçeneği Görev Zamanlayıcı'yı kullanır, bu yüzden her oturum açışınızda
  onay sorulmaz. Seçenek yalnızca program Program Files klasöründen çalışırken kullanılabilir.

## Sınırlar

- Ctrl+Alt+Tab, AltGr+Tab ve Win+Tab Windows'ta kalır.
- Hile korumalı bazı oyunlar, klavyeyi dinleyen programları kabul etmeyebilir. Sorun yaşarsanız
  (Alt)TabHere'i simgesinden kapatın.
- Ekran okuyucular seçili pencereyi okumayabilir.
- Çok sayıda Mağaza uygulaması açıksa liste yavaş diskte geç görünebilir.
- Yapışkan Tuşlar açıkken liste, Alt'a yeniden basana kadar ekranda kalabilir.
- "Windows ile başlat", bilgisayar başına tek bir yönetici hesabını destekler.

## Kaldırma

**Ayarlar > Uygulamalar > Yüklü uygulamalar** bölümünden kaldırın. Açılış görevi ve kaldıran
hesabın ayarları da silinir.

<details>
<summary><b>Kaynak koddan derleme</b></summary>

MSVC araç zinciriyle [Rust](https://rustup.rs), Visual Studio C++ derleme araçları ve kurulum
dosyası için [Inno Setup 6](https://jrsoftware.org/isinfo.php) gerekir.

```powershell
cargo test
powershell -ExecutionPolicy Bypass -File installer\build.ps1
```

Kurulum dosyası `target\installer` klasörüne yazılır. Inno Setup başka bir yerdeyse
`-Iscc <yol>` ekleyin. Release derlemesi yönetici izni ister, debug derlemesi istemez.

Dil eklemek için `locales/en.txt` dosyasını kopyalayıp çevirin ve `src/i18n.rs` içindeki
`LOCALES` listesine ekleyin.

</details>

## Lisans

[MIT](LICENSE)
