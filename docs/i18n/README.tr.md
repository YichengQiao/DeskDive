<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/deskdive-logo-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="../../assets/deskdive-logo-light.png">
  <img alt="DeskDive" src="../../assets/deskdive-logo-light.png" width="300">
</picture>

# DeskDive

**Linux, macOS ve Windows için Rust ile yazılmış açık kaynaklı masaüstü denetim aracı.**
**Her modelle çalışır. Yaklaşık 10–14 MB boyutunda tek bir çalıştırılabilir dosya. Denetimi anında devralın ve işlemleri kendi bilgisayarınızda onaylayın.**

<sub>v0.3 sürümünden mi geçiyorsunuz? Discussions bölümündeki <a href="https://github.com/lymvista/DeskDive/discussions">v0.4.0 sürümüne geçiş ve mimari kılavuzunu</a> okuyun.</sub>

<p>
  <a href="../../README.md">English</a> |
  <a href="../../README.zh-CN.md">简体中文</a> |
  <a href="README.ja.md">日本語</a> |
  <a href="README.ko.md">한국어</a> |
  <a href="README.es.md">Español</a> |
  <a href="README.pt-BR.md">Português</a> |
  <a href="README.ru.md">Русский</a> |
  Türkçe
</p>

<p>
  <a href="https://github.com/lymvista/DeskDive/releases/tag/v0.4.1"><img alt="v0.4.1 sürümü" src="https://img.shields.io/badge/release-v0.4.1-D94E28?style=flat-square"></a>
  <a href="../../LICENSE-MIT"><img alt="MIT veya Apache-2.0 lisansı" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-111214?style=flat-square"></a>
  <img alt="Platformlar" src="https://img.shields.io/badge/platform-Linux%20|%20macOS%20|%20Windows-555555?style=flat-square">
  <a href="../../skills/deskdive/SKILL.md"><img alt="Claude Code, Codex, OpenCode ve Cursor ile çalışır" src="https://img.shields.io/badge/works%20with-Claude%20Code%20|%20Codex%20|%20OpenCode%20|%20Cursor-111214?style=flat-square"></a>
</p>

<img alt="DeskDive, Google Chrome ve Excalidraw'ı denetliyor. Tıklamaları alttaki pencereye ileten HUD ekran görüntüsünde görünmüyor. Silme işlemi onay bekliyor ve oturum anında durdurulabiliyor." src="../../assets/deskdive-demo.gif" width="880">

<sub>Google Chrome ve Excalidraw ile alınan bu canlı X11 kaydında, tıklamaları alttaki pencereye ileten HUD yakalanan karelere girmiyor. Tuvali temizlemeden önce `Confirm action?` sorusuyla açık onay isteniyor. Stop komutuna `10.74 ms`, Cancel komutuna `15.89 ms` içinde yanıt veriliyor.</sub>

</div>

DeskDive, herhangi bir yapay zekâ modelinin veya kullandığınız kodlama ajanının ekranı düşük gecikmeyle izlemesini, fare işaretçisini ve klavyeyi denetlemesini sağlar. Ekrana eklediği katmanlar tıklamaları alttaki pencereye iletir. Electron ya da CUDA gerektirmez. Fiziksel fare veya klavye girdisi otomasyonu hemen duraklatır. Riskli işlemler, yerel masaüstünde `Confirm` düğmesine tıklamanızı bekler. Harici MCP istemcileri bu onayı veremez veya atlayamaz.

---

## Kurulum

### Kodlama ajanınızla kurulum

Aşağıdaki isteği Claude Code, Codex, OpenCode veya Cursor'a yapıştırın. Dilerseniz `npx skills add lymvista/DeskDive` komutuyla beceriyi doğrudan ekleyebilirsiniz.

```text
Read https://raw.githubusercontent.com/lymvista/DeskDive/main/skills/deskdive/SKILL.md and set up DeskDive for me. Install the binary, run `deskdive doctor --json`, and register it with `deskdive connect <claude-code|codex|opencode|cursor>` without changing existing providers or environment variables.
```

### Doğrudan kurulum

```sh
# Linux veya macOS (Linux sürüm arşivlerine Wayland desteği dahildir)
curl -fsSL https://raw.githubusercontent.com/lymvista/DeskDive/main/scripts/install.sh | sh

# Kaynak koddan kurulum (Rust 1.89+, Linux'ta --features wayland seçeneğini ekleyin)
cargo install --locked --git https://github.com/lymvista/DeskDive
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/lymvista/DeskDive/main/scripts/install.ps1 | iex
```

Resmî derlenmiş dosyalar ve `SHA256SUMS` yalnızca [GitHub Releases](https://github.com/lymvista/DeskDive/releases) üzerinden yayımlanır. Bağlantılar [lymvista.github.io/DeskDive](https://lymvista.github.io/DeskDive/) adresinde de listelenir. Üçüncü taraf indirme siteleri ve topluluk paketleri projeden bağımsızdır ve eski sürümlere yönlendirebilir. İndirdiğiniz dosyaları çalıştırmadan önce sağlama toplamlarını ilgili sürümün `SHA256SUMS` dosyasıyla karşılaştırın.

<details>
<summary>v0.4.1 sürümü için doğrudan indirme bağlantıları ve platforma göre ilk çalıştırma notları</summary>

| Platform | Arşiv (yanında `SHA256SUMS` dosyası bulunur) | Hedef üçlüsü |
| --- | --- | --- |
| Windows x64 | [`deskdive-x86_64-pc-windows-msvc.zip`](https://github.com/lymvista/DeskDive/releases/download/v0.4.1/deskdive-x86_64-pc-windows-msvc.zip) | `x86_64-pc-windows-msvc` |
| macOS Apple Silicon | [`deskdive-aarch64-apple-darwin.tar.gz`](https://github.com/lymvista/DeskDive/releases/download/v0.4.1/deskdive-aarch64-apple-darwin.tar.gz) | `aarch64-apple-darwin` |
| macOS Intel | [`deskdive-x86_64-apple-darwin.tar.gz`](https://github.com/lymvista/DeskDive/releases/download/v0.4.1/deskdive-x86_64-apple-darwin.tar.gz) | `x86_64-apple-darwin` |
| Linux x86_64 | [`deskdive-x86_64-unknown-linux-gnu.tar.gz`](https://github.com/lymvista/DeskDive/releases/download/v0.4.1/deskdive-x86_64-unknown-linux-gnu.tar.gz) | `x86_64-unknown-linux-gnu` |
| Linux ARM64 | [`deskdive-aarch64-unknown-linux-gnu.tar.gz`](https://github.com/lymvista/DeskDive/releases/download/v0.4.1/deskdive-aarch64-unknown-linux-gnu.tar.gz) | `aarch64-unknown-linux-gnu` |

- **Windows** derlemelerinde henüz Authenticode imzası yoktur. Dosyayı [`SHA256SUMS`](https://github.com/lymvista/DeskDive/releases/download/v0.4.1/SHA256SUMS) ile doğrulayın. SmartScreen uyarı gösterirse **Ek bilgi -> Yine de çalıştır** seçeneğini kullanın.
- **macOS** üzerinde `SHA256SUMS` ile doğrulama yaptıktan sonra karantinayı kaldırın (`xattr -d com.apple.quarantine "$(command -v deskdive)"`). Ardından Ekran Kaydı ve Erişilebilirlik izinlerini verin. Ayrıntılar için [docs/macos.md](../../docs/macos.md) dosyasına bakın.
- **Linux X11 / Wayland** sürüm arşivleri `--features wayland` seçeneğiyle derlenir ve `GLIBC 2.39` (Ubuntu 24.04) sürümünü hedefler. KDE Plasma kullanıyorsanız `deskdive register` komutunu bir kez çalıştırın. Ayrıntılar için [docs/wayland.md](../../docs/wayland.md) dosyasına bakın.

</details>

---

## Kullanım

> **Arayüz dilleri**
>
> DeskDive v0.4.1 sürümünün arayüzü 7 dilde sunulur. Bunlar İngilizce, Basitleştirilmiş Çince, Japonca, Korece, İspanyolca, Brezilya Portekizcesi ve Rusçadır. Türkçe arayüz bu sürümde yer almaz.
>
> Bu Türkçe belge ve Türkçe web sayfaları, topluluğun değerlendirmesi için projenin bir çatalında (fork) hazırlanan prototiplerdir. Taslaklarla birlikte belgelerin dil sayısı 8'e ulaşır. Türkçe sayfalar yayımlanana kadar ilgili bağlantılar çalışmayabilir.

| Kullanım biçimi | Başlatma komutu | Açıklama |
| --- | --- | --- |
| **Bağımsız kullanım** | `deskdive ui`<br>`deskdive run --text-only` | İlk çalıştırmada 3 adımlı kurulum sihirbazı, 7 arayüz dili ve 4 görünümlü terminal konsolu (`Live`, `Models`, `Activity`, `System`). İsteğe bağlı yerel ekran kaydı, sesli veya yazılı oturumlar. |
| **Kodlama ajanları için MCP** | `deskdive connect claude-code`<br><sub>Diğer seçenekler arasında `codex`, `opencode` ve `cursor` bulunur.</sub> | Mevcut sağlayıcıları değiştirmeden `deskdive mcp` kaydını oluşturur. 6 araç sunar (`desktop_observe`, `desktop_act`, `overlay_annotate`, `session_status`, `session_resume`, `session_stop`). |
| **Komut satırı ve yerel ACP** | `deskdive doctor --json`<br>`deskdive uplink list` | `--json` destekli 19 komut (aralarında `provider`, `credential`, `daemon`, `session`, `record`, `memory`, `usage` ve `history` bulunur). Ayrıca `qwen`, `gemini`, `claude-agent-acp`, `codex-acp` ve `qodercli` için yerel ACP bağlantıları sunar. |

Ayrıntılı yönergeler ve örnekler [docs/cli-and-tui.md](../../docs/cli-and-tui.md) ve [docs/configuration.md](../../docs/configuration.md) dosyalarında yer alır. Bilgisayarınızı API anahtarı kullanmadan denetlemek için `deskdive doctor --json` veya `deskdive self-check` komutunu çalıştırın.

---

## Mimari

![DeskDive v0.4 sürümünün dört katmanlı mimarisi](../../assets/deskdive-how-it-works.png)

DeskDive dört katmandan oluşur. İlk katman giriş noktalarını (`ui`, `cli`, `mcp`, `uplink`, yerel HUD ve sistem tepsisi) içerir. İkinci katmanda sürekli çalışan bir arka plan hizmeti bulunur. Bu hizmet, masaüstünü aynı anda tek bir sürecin denetlemesini sağlar ve güvenlik denetimlerini yerel olarak yürütür. Üçüncü katman, model isteklerini beş role (`Speech`, `Brain`, `Decide`, `Motor`, `Verify`) yönlendirir. Yalnızca `Brain` zorunludur. Varsayılan hareket ve doğrulama işlevleri CUDA gerektirmez. Dördüncü katman `X11`, `Wayland`, `macOS` ve `Windows` için ortak bir arayüz sunan dört masaüstü arka ucundan oluşur. Ayrıntılar için [docs/architecture.md](../../docs/architecture.md) dosyasına ve [v0.4.0 mimari notuna](https://lymvista.github.io/DeskDive/notes/v0-4-architecture/) bakın.

---

## Güvenlik ve veri paylaşımı

- **Denetimi fiziksel olarak devralmak** için fareyi hareket eşiğini aşacak kadar oynatın veya herhangi bir tuşa basın. Otomasyon hemen duraklar ve basılı tuttuğu tüm tuşları ve fare düğmelerini bırakır.
- **Oturumu anında durdurmak** için `Escape` tuşuna iki kez basın veya HUD'daki `Stop` düğmesine tıklayın.
- **Yerel `Confirm` onayı** olmadan riskli işlemler yürütülmez. İşlem, kendi masaüstünüzdeki ekran katmanında `Confirm` düğmesine tıklamanızı bekler. MCP istemcileri veya yazılımla üretilen girdi olayları bu işlemleri onaylayamaz. Wayland'da işaretçi arka ucu girdinin fiziksel bir aygıttan geldiğini doğrulayamazsa onay kartları `Unavailable` sonucunu döndürür.
- **HUD hariç yakalama** sayesinde DeskDive'ın kendi ekran katmanı yakalanan karelerde görünmez.

| Kullanım biçimi | Bilgisayardan gönderilen veriler | Hedef |
| --- | --- | --- |
| `doctor` / `self-check` / `bench` | Veri gönderilmez. Yalnızca yapılandırılmış uç noktalara TCP bağlantısı sınanır. | Yerel bilgisayar |
| Yerel `Ollama` + Whisper + `direct` / `os` | Yok | `127.0.0.1` / yerel ağınız |
| İstek ve yanıta dayalı API (`DeepSeek`, OpenAI uyumlu API, Anthropic) | HUD içermeyen ekran görüntüleri ve istem metni | Yapılandırılmış uç nokta |
| Canlı ses ve ekran (`Gemini 4 Live`, `Qwen Omni`) | Mikrofondan alınan ses ve düzenli aralıklarla yakalanan kareler | Yapılandırılmış gerçek zamanlı API |

---

## DeskDive ve OpenAI Skydive karşılaştırması

![DeskDive v0.4 ile OpenAI Skydive karşılaştırması](../../assets/deskdive-benchmarks.png)

| Özellik | DeskDive | OpenAI Skydive |
| --- | --- | --- |
| **Lisans** | `MIT OR Apache-2.0` | Tescilli yazılım |
| **Modeller** | Beş rolün her biri için istediğiniz modeli seçip değiştirebilirsiniz | Yalnızca OpenAI modelleri |
| **Platformlar** | Linux (X11 ve Wayland), macOS, Windows | macOS ve Windows için ChatGPT uygulaması. Linux desteği yoktur. |
| **Dağıtım ve maliyet** | Tek çalıştırılabilir dosya (~10–14 MB). Yerel kullanım ücretsizdir ($0). Kendi API anahtarlarınızı da kullanabilirsiniz. | ChatGPT Pro (`$100–$500/mo`) veya Business Premium (`$125/mo`). Plus ve Business Standard için 2 Ocak 2027'ye kadar haftada 1 saatlik promosyon. |
| **Arayüzler** | 7 dilde terminal arayüzü (TUI), 19 komut sunan CLI (`--json`), MCP ve yerel ACP | Son kullanıcılara yönelik masaüstü arayüzü |

*Karşılaştırma 20 Aralık 2026 tarihindeki durumu yansıtır.*

---

## Dört masaüstü ortamında doğrulanan sonuçlar

| Ortam | Dosya boyutu | Öne çıkan ölçümler | Destek kapsamı |
| --- | --- | --- | --- |
| **Linux X11** | `13.8 MiB` | 1080p ekran yakalama `5.74 ms`, Stop komutuna yanıt `10.74 ms`, Dexter ile işaretçi konumlandırma `24.83 ms` | Ekran yakalama, girdi, HUD ve onay tam olarak desteklenir. GPU kullanan yardımcı süreçler isteğe bağlıdır. |
| **Linux Wayland** | `13.8 MiB` | KWin `ScreenShot2` ile `21.24 ms`, Sway'de çalışırken ölçek değiştirme `1.0 <-> 1.5` | Linux sürümlerine dahildir. Girdinin fiziksel kaynağı doğrulanamıyorsa onay verilmez. `--session x11` seçeneği XWayland kullanır. |
| **macOS Apple Silicon** | `10.2 MiB` | Apple M4 üzerinde 5 senaryoda denetim devralındığında basılı girdilerin bırakılma süresi `5.57–10.63 ms p50` | Karantinayı kaldırın ve Ekran Kaydı ile Erişilebilirlik izinlerini verin. |
| **Windows 10/11** | `11.4 MiB` | Katmanlı HUD (`100%`/`150%` DPI), sistem tepsisi simgesinin geri yüklenmesi, arka plan hizmetinin terminal arayüzünden başlatılması `~872 ms` | Farklı DPI değerlerine sahip monitörleri aynı anda kullanma desteği `v0.4.x` serisi için planlanıyor. |

Ölçüm yönteminin tamamı, Decider performans testleri ve platform notları [docs/benchmarks.md](../../docs/benchmarks.md) dosyasında yer alır.

---

## Belgeler ve topluluk

- **Kılavuzlar** · [Mimari](../../docs/architecture.md) · [Yapılandırma (`v1` ve `v0.3` sürümünden geçiş)](../../docs/configuration.md) · [CLI, TUI ve ACP](../../docs/cli-and-tui.md) · [Performans testleri ve notlar](../../docs/benchmarks.md) · [macOS](../../docs/macos.md) · [Wayland ve X11](../../docs/wayland.md)
- **Web ve yapay zekâ dizini** · [Web sitesi (Türkçe taslak)](https://lymvista.github.io/DeskDive/tr/) · [v0.4.0 mimari notu (Türkçe taslak dahil 8 dilde)](https://lymvista.github.io/DeskDive/notes/v0-4-architecture/tr/) · [`llms.txt`](https://lymvista.github.io/DeskDive/llms.txt) · [`SKILL.md`](../../skills/deskdive/SKILL.md)
- **Topluluk ve yönetişim** · [Tartışmalar](https://github.com/lymvista/DeskDive/discussions) · [CONTRIBUTING.md](../../CONTRIBUTING.md) · [GOVERNANCE.md](../../GOVERNANCE.md) · [CODE_OF_CONDUCT.md](../../CODE_OF_CONDUCT.md) · [SECURITY.md](../../SECURITY.md) · [Kod imzalama politikası](../../SECURITY.md#code-signing-policy) · [NOTICE](../../NOTICE) · [`MIT`](../../LICENSE-MIT) veya [`Apache-2.0`](../../LICENSE-APACHE)
