# ساخت بسته و انتشار ClipNest

## بررسی محلی

پیش‌نیازهای محیط ساخت را با `make bootstrap` بررسی کن. برای بستهٔ Debian،
`cargo-deb` و `dpkg-dev` هم لازم‌اند.

```bash
cargo install cargo-deb --locked
make check
make dist CARGO_FLAGS=--locked
make dist-verify
```

`dist/` بستهٔ Debian برای معماری دستگاه، تاربال باینری، تاربال سورس و دستورهای بسته‌بندی
RPM و Arch را دارد. `make deb-verify` محتویات بستهٔ Debian را استخراج و باینری آن را اجرا
می‌کند. `packaging/tests/install-smoke.sh --no-install` فایل‌های اکستنشن بسته را با سورس
مقایسه می‌کند.

## انتشار روی GitHub

۱. نسخهٔ پکیج را در `Cargo.toml` و `Cargo.lock` به‌روز کن و تغییرات را در
[CHANGELOG](../CHANGELOG.md) بنویس. برای تغییر در اکستنشن، عدد نسخه در
`extension/metadata.json` را هم افزایش بده.
۲. تغییرات آزمایش‌شده را به `main` بفرست. تگ نسخه را روی همان کامیت ثبت کن و بفرست.

```bash
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
git tag -a "v$version" -m "ClipNest $version"
git push origin "v$version"
```

ورک‌فلوی [Release](../.github/workflows/release.yml) بسته‌ها را از تگ می‌سازد. بیلدهای
Debian و تاربال روی Ubuntu 24.04 ساخته می‌شوند. RPM با باینری همان معماری ساخته می‌شود.
کارهای arm64 اختیاری‌اند. تاربال سورس، دستورهای Arch و RPM و `SHA256SUMS` به Release
پیوست می‌شوند.

پس از پایان، فایل‌های Release را با `SHA256SUMS` بررسی کن و با `clipnest version`
مطمئن شو نسخهٔ باینری با تگ برابر است.
