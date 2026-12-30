# Сборка Android-версии без Gradle и Android Studio: aapt2 → javac → d8 → zipalign → apksigner.
#
#   . C:\Dev\env.ps1
#   .\android\build.ps1             # → dist\BestKeyboard.apk
#   .\android\build.ps1 -Test       # проверки без Android (нужна только Java)
#   .\android\build.ps1 -Install    # собрать и поставить на устройство по USB (adb)
#   .\android\build.ps1 -Config папка  # панели и настройки не из dist\config (для выпуска)
#
# Нужны JAVA_HOME и ANDROID_HOME (их задаёт env.ps1). Панели по умолчанию берутся из defaults —
# те же файлы, что вшиты в Windows-версию. Работа идёт в C:\Dev\target\android: инструменты Android
# не всегда понимают кириллицу в путях.
param([switch]$Test, [switch]$Install, [string]$Config)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$src = $PSScriptRoot

function Fail($msg) { Write-Host $msg -ForegroundColor Red; exit 1 }
function Run($exe) {
    & $exe @args
    if ($LASTEXITCODE -ne 0) { Fail "Ошибка: $(Split-Path $exe -Leaf) $args" }
}

if (-not $env:JAVA_HOME) { Fail 'JAVA_HOME не задан: сначала . C:\Dev\env.ps1' }
$javac = Join-Path $env:JAVA_HOME 'bin\javac.exe'
$jar = Join-Path $env:JAVA_HOME 'bin\jar.exe'
$keytool = Join-Path $env:JAVA_HOME 'bin\keytool.exe'
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path (Split-Path $env:JAVA_HOME -Parent) 'target' }
$out = Join-Path $targetDir 'android'

# --- Проверки без Android ---------------------------------------------------------------------------
# Вся логика клавиатуры — общий движок на Rust: его тесты (и чтение своих настроек из dist\config).
if ($Test) {
    $user = Join-Path $root 'dist\config'
    if (Test-Path (Join-Path $user 'panels')) { $env:BK_CONFIG = $user }
    Push-Location $root
    try { & cargo test } finally { Pop-Location }
    exit $LASTEXITCODE
}

# --- Инструменты Android ---------------------------------------------------------------------------
$sdk = $env:ANDROID_HOME
if (-not $sdk) { Fail 'ANDROID_HOME не задан: сначала . C:\Dev\env.ps1' }
# Только обычные версии: android-35, 35.0.0 (без предварительных вроде android-36-ext или 36.0.0-rc1).
$platform = Get-ChildItem (Join-Path $sdk 'platforms') -Directory | Where-Object { $_.Name -match '^android-\d+$' } |
    Sort-Object { [int]($_.Name -replace '\D', '') } -Descending | Select-Object -First 1
$bt = Get-ChildItem (Join-Path $sdk 'build-tools') -Directory | Where-Object { $_.Name -match '^\d+(\.\d+)+$' } |
    Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1
if (-not $platform -or -not $bt) { Fail "Нет платформы или build-tools в $sdk" }
$androidJar = Join-Path $platform.FullName 'android.jar'
$aapt2 = Join-Path $bt.FullName 'aapt2.exe'
$aapt = Join-Path $bt.FullName 'aapt.exe'
$d8 = Join-Path $bt.FullName 'd8.bat'
$zipalign = Join-Path $bt.FullName 'zipalign.exe'
$apksigner = Join-Path $bt.FullName 'apksigner.bat'
$targetSdk = [int]($platform.Name -replace '\D', '')

# Версия — как у Windows-версии, номер сборки — число коммитов (растёт, чтобы обновление ставилось поверх).
$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$code = 1
try { $code = [int](git -C $root rev-list --count HEAD) + 1 } catch { }

if (Test-Path $out) { Remove-Item -Recurse -Force $out }
$work = Join-Path $out 'work'
# pkg — то, что дописывается в APK после aapt2: classes.dex и assets.
$pkg = Join-Path $out 'pkg'
New-Item -ItemType Directory -Force $work, "$out\classes", "$out\gen", "$pkg\assets\config\panels", "$pkg\assets\fonts" | Out-Null

# Исходники — в путь без кириллицы.
Copy-Item -Recurse (Join-Path $src 'res') (Join-Path $work 'res')
Copy-Item (Join-Path $src 'AndroidManifest.xml') $work

# Панели и настройки: рабочие из dist\config (те, что сейчас у Windows-версии), иначе — из defaults.
# state.toml и удалённые панели не нужны. Плавающая кнопка (float) нужна в плавающем режиме.
$config = if ($Config) { $Config } else { Join-Path $root 'dist\config' }
if (-not (Test-Path (Join-Path $config 'panels'))) { $config = Join-Path $root 'defaults' }
Write-Host "Панели — из $config"
Copy-Item (Join-Path $config 'settings.toml') "$pkg\assets\config\"
Get-ChildItem (Join-Path $config 'panels') -Filter *.toml |
    ForEach-Object { Copy-Item $_.FullName "$pkg\assets\config\panels\" }
if (Test-Path (Join-Path $config 'icons')) { Copy-Item -Recurse (Join-Path $config 'icons') "$pkg\assets\config\icons" }

# Шрифт подписей из settings.toml — если он есть в Windows (например, Comfortaa, лицензия OFL).
$font = (Select-String -Path (Join-Path $config 'settings.toml') -Pattern '^font\s*=\s*"(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$fontFile = @("$env:LOCALAPPDATA\Microsoft\Windows\Fonts\$font.ttf", "$env:WINDIR\Fonts\$font.ttf") | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($fontFile) { Copy-Item $fontFile "$pkg\assets\fonts\$font.ttf" }
else { Write-Host "Шрифт $font не найден — на Android будет системный." -ForegroundColor Yellow }

# Шрифт значков для кодов вроде E8C8 — тот же, что у Windows-версии: Segoe Fluent Icons или Segoe MDL2 Assets.
$iconFont = @("$env:WINDIR\Fonts\SegoeIcons.ttf", "$env:WINDIR\Fonts\segmdl2.ttf") | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($iconFont) { Copy-Item $iconFont "$pkg\assets\fonts\icons.ttf" }
else { Write-Host "Шрифт значков Windows не найден — значки-коды будут подписями." -ForegroundColor Yellow }

Write-Host "Ресурсы (aapt2)…"
Push-Location $work
try {
    Run $aapt2 compile --dir res -o "$out\res.zip"
    # assets не через -A: aapt2 на Windows пишет в имена обратные косые (assets/config\panels\…).
    Run $aapt2 link -o "$out\base.apk" -I $androidJar --manifest AndroidManifest.xml `
        --java "$out\gen" --min-sdk-version 26 --target-sdk-version $targetSdk `
        --version-code $code --version-name $version "$out\res.zip"
} finally { Pop-Location }

Write-Host "Java (javac)…"
$javaFiles = @(Get-ChildItem (Join-Path $src 'src') -Recurse -Filter *.java) + @(Get-ChildItem "$out\gen" -Recurse -Filter *.java) |
    ForEach-Object { $_.FullName }
$argFile = Join-Path $out 'javac.args'
# Пути в файле аргументов — в кавычках и с прямыми косыми (javac читает его сам, кириллица — в UTF-8).
[IO.File]::WriteAllLines($argFile, [string[]]($javaFiles | ForEach-Object { '"' + ($_ -replace '\\', '/') + '"' }), (New-Object Text.UTF8Encoding $false))
Run $javac '-J-Dfile.encoding=UTF-8' -encoding UTF-8 --release 8 '-Xlint:-options' -classpath $androidJar -d "$out\classes" "@$argFile"

Write-Host "Rust (cargo, aarch64)…"
# Служебные программы сборки (build.rs) собираются под Windows; без флага -Clink-self-contained,
# который cargo при сборке под другую систему им не передаёт, нужен gcc из самого Rust (с libgcc_eh).
$hostGcc = Join-Path $env:RUSTUP_HOME 'toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained\x86_64-w64-mingw32-gcc.exe'
if (Test-Path $hostGcc) { $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $hostGcc }
# Та же библиотека, что у Windows-версии (src/lib.rs), — как .so для Android.
Run cargo rustc --quiet --manifest-path (Join-Path $root 'Cargo.toml') --lib --crate-type cdylib --target aarch64-linux-android --release
New-Item -ItemType Directory -Force "$pkg\lib\arm64-v8a" | Out-Null
Copy-Item (Join-Path $targetDir 'aarch64-linux-android\release\libbest_keyboard.so') "$pkg\lib\arm64-v8a\"

Write-Host "DEX (d8)…"
Run $jar cf "$out\classes.jar" -C "$out\classes" .
Run $d8 --release --min-api 26 --lib $androidJar --output $pkg "$out\classes.jar"

Write-Host "APK…"
if (-not (Test-Path $aapt)) { Fail "Нет $aapt" }
# Имена записей — от папки pkg и с прямыми косыми.
$entries = Get-ChildItem $pkg -Recurse -File | ForEach-Object { $_.FullName.Substring($pkg.Length + 1) -replace '\\', '/' }
Push-Location $pkg
try { Run $aapt add "$out\base.apk" @entries | Out-Null } finally { Pop-Location }
Run $zipalign -f 4 "$out\base.apk" "$out\aligned.apk"

# Свой ключ подписи: лежит рядом с SDK, не в репозитории. Без него обновление не встанет поверх.
# Выпуск на GitHub (.github/workflows/release.yml) передаёт ключ и пароли из секретов через BK_KEYSTORE*.
$keystore = if ($env:BK_KEYSTORE) { $env:BK_KEYSTORE } else { Join-Path (Split-Path $sdk -Parent) 'bestkeyboard.keystore' }
$ksAlias = if ($env:BK_KEY_ALIAS) { $env:BK_KEY_ALIAS } else { 'bestkeyboard' }
$ksPass = if ($env:BK_KEYSTORE_PASSWORD) { $env:BK_KEYSTORE_PASSWORD } else { 'bestkeyboard' }
$keyPass = if ($env:BK_KEY_PASSWORD) { $env:BK_KEY_PASSWORD } else { $ksPass }
if ($env:BK_KEYSTORE -and -not (Test-Path $keystore)) { Fail "Нет ключа подписи $keystore" }
if (-not (Test-Path $keystore)) {
    Write-Host "Создаю ключ подписи $keystore"
    Run $keytool -genkeypair -keystore $keystore -alias bestkeyboard -keyalg RSA -keysize 2048 -validity 36500 `
        -storepass bestkeyboard -keypass bestkeyboard -dname 'CN=Best keyboard'
}
$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force $dist | Out-Null
$apk = Join-Path $dist 'BestKeyboard.apk'
# Пароли — через переменные окружения, а не в командной строке (её видно в логах).
$env:BK_KS_PASS = $ksPass
$env:BK_KEY_PASS = $keyPass
Run $apksigner sign --ks $keystore --ks-key-alias $ksAlias --ks-pass env:BK_KS_PASS --key-pass env:BK_KEY_PASS `
    --out "$out\signed.apk" "$out\aligned.apk"
Copy-Item -Force "$out\signed.apk" $apk
Write-Host ("Готово: dist\BestKeyboard.apk ({0:N0} КБ, версия $version, сборка $code)" -f ((Get-Item $apk).Length / 1KB)) -ForegroundColor Green

if ($Install) {
    $adb = Join-Path $sdk 'platform-tools\adb.exe'
    Run $adb install -r "$out\signed.apk"
}
