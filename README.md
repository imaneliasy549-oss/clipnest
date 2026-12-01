# ClipNest

تاریخچهٔ کلیپ‌بورد برای **GNOME روی Wayland**. با `Super+Shift+V` پنل را باز کن،
در متن و تصویرهای کپی‌شده بگرد و مورد دلخواه را کپی یا پیست کن.

ClipNest is a clipboard history manager for **GNOME on Wayland**. Press
`Super+Shift+V` to search copied text and images, then pick an entry to copy
or paste it.

## نصب و راه‌اندازی

در نشست GNOME، نصب‌کننده را دانلود و با حساب عادی اجرا کن:

```bash
curl -fLo clipnest-install.sh https://github.com/imaneliasy549-oss/clipnest/releases/latest/download/install.sh
sh clipnest-install.sh
```

نصب‌کننده بستهٔ متناسب با دستگاه را دریافت می‌کند، چک‌سام را می‌سنجد و میانبر GNOME
را تنظیم می‌کند. اگر بستهٔ آماده با سیستم سازگار نباشد، می‌تواند با Rust از سورس بسازد.
یک‌بار از نشست GNOME خارج و دوباره وارد شو و ClipNest را از منوی برنامه‌ها یا با
`Super+Shift+V` باز کن.

برای نصب وابستگی‌ها با مدیر بسته، نصب از سورس و بسته‌های DEB، RPM و Arch، [راهنمای نصب](docs/INSTALL.md) را ببین.

## استفاده

| کار | میانبر یا دستور |
| --- | --- |
| باز کردن پنل تاریخچه | `Super+Shift+V` |
| انتخاب مورد | `Enter`، کلیک یا `Alt+1` تا `Alt+9` |
| کپی به‌صورت متن ساده | `Ctrl+Shift+V` |
| پین یا حذف مورد | `Ctrl+P` یا `Delete` |
| ذخیرهٔ متن انتخاب‌شده به‌عنوان متن آماده | `Ctrl+S` |
| توقف یا ازسرگیری ثبت | دکمهٔ بالای پنل یا `Ctrl+Shift+P` |
| نمایش موقت اعتبارنامه | `Ctrl+R` |
| تنظیم رفتار پیست، میانبر و زبان | دکمهٔ تنظیمات یا `Ctrl+,` |
| گرفتن مجوز پیست خودکار | `clipnest paste-access` |
| فهرست دستورها | `clipnest help` |

تاریخچه در SQLite روی همین دستگاه ذخیره می‌شود. از پنجرهٔ تنظیمات می‌توان سقف تاریخچه،
برنامه‌های مستثنا و رفتار پیست خودکار را تغییر داد. [راهنمای استفاده](docs/USAGE.md)

## مستندات

- [عیب‌یابی نصب و پیست](docs/TROUBLESHOOTING.md)
- [معماری و پروتکل D-Bus](docs/ARCHITECTURE.md)
- [تغییرات نسخه‌ها](CHANGELOG.md) و [نقشهٔ راه](docs/ROADMAP.md)
- [ساخت بسته و انتشار](docs/RELEASING.md)

## توسعه

برای ساخت از سورس به Rust، GTK 4، libadwaita و SQLite نیاز داری.
`make bootstrap` پیش‌نیازها را بررسی می‌کند و `make check` تست‌ها و Clippy را اجرا می‌کند.

```bash
make bootstrap
make check
make build
```

- `src/` دیمن Rust، پنل GTK و رابط خط فرمان
- `extension/` اکستنشن GNOME Shell و تست‌های آن
- `data/`، `debian/` و `packaging/` فایل‌های نصب و بسته‌بندی

مجوز [MIT](LICENSE)
