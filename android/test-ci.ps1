# Disposable Windows guest signing only. Never publish the key or the APK.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:RUNNER_OS -cne 'Windows') { throw 'Windows guest required' }
$work = Join-Path $env:RUNNER_TEMP ('paste3000-android-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory $work | Out-Null
$env:CARGO_TARGET_DIR = Join-Path $work 'target'
$env:JAVA_TOOL_OPTIONS = '-Dfile.encoding=UTF-8'
try {
    python -B android/test_share.py $work
    if ($LASTEXITCODE -ne 0) { throw 'Share lifecycle failed' }
    python -B android/test_sync.py $work
    if ($LASTEXITCODE -ne 0) { throw 'Background sync contracts failed' }
    $legacy = [regex]::Match((Get-Content -Raw crates/paste-core/tests/portable_snapshot.rs), 'const LEGACY: &str = "([0-9a-f]+)";')
    if (!$legacy.Success) { throw 'Missing desktop fixture' }
    [IO.File]::WriteAllBytes("$work/desktop.bin", [Convert]::FromHexString($legacy.Groups[1].Value))
    javac -encoding UTF-8 --release 8 -d $work android/src/app/paste3000/companion/Snapshot.java android/test/app/paste3000/companion/Interop.java
    if ($LASTEXITCODE -ne 0) { throw 'Java compile failed' }
    java "-Djava.library.path=$env:CARGO_TARGET_DIR/release" -cp $work app.paste3000.companion.Interop "$work/desktop.bin" "$work/mobile.bin"
    if ($LASTEXITCODE -ne 0) { throw 'JNI compatibility failed' }
    $sdk = Join-Path $work 'sdk'
    New-Item -ItemType Directory $sdk | Out-Null
    foreach ($name in 'platforms', 'build-tools') {
        New-Item -ItemType Junction -Path "$sdk/$name" -Target "$env:ANDROID_HOME/$name" | Out-Null
    }
    New-Item -ItemType Junction -Path "$sdk/ndk" -Target "$env:ANDROID_HOME/ndk/27.2.12479018/toolchains/llvm/prebuilt/windows-x86_64" | Out-Null
    $env:PASTE3000_SIGN_PASS = [guid]::NewGuid().ToString('N')
    keytool -genkeypair -alias paste3000-test -keystore "$work/guest.p12" -storepass:env PASTE3000_SIGN_PASS -keypass:env PASTE3000_SIGN_PASS -dname 'CN=Paste3000 Disposable CI' -keyalg RSA -keysize 3072 -validity 30 -noprompt
    if ($LASTEXITCODE -ne 0) { throw 'Ephemeral test key failed' }
    python -B android/build.py --sdk $sdk --temp $work --keystore "$work/guest.p12" --out "$work/guest.apk"
    if ($LASTEXITCODE -ne 0) { throw 'Invalid companion APK' }
    Copy-Item "$env:CARGO_TARGET_DIR/x86_64-linux-android/release/libpaste3000_mobile.so" -Destination "$env:RUNNER_TEMP/libpaste3000_mobile.so"
} finally {
    Remove-Item Env:PASTE3000_SIGN_PASS -ErrorAction SilentlyContinue
    foreach ($name in 'platforms', 'build-tools', 'ndk') {
        $link = Join-Path $work "sdk/$name"
        if ([IO.Directory]::Exists($link)) { [IO.Directory]::Delete($link) }
    }
    Remove-Item -LiteralPath $work -Force -Recurse
}
