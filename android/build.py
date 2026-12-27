"""Build and verify the Windows-hosted, locally signed Android companion."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory

from test_apk import verify

HERE = Path(__file__).resolve().parent
TARGETS = {
    'arm64-v8a': ('aarch64-linux-android', 'aarch64-linux-android26'),
    'armeabi-v7a': ('armv7-linux-androideabi', 'armv7a-linux-androideabi26'),
    'x86_64': ('x86_64-linux-android', 'x86_64-linux-android26'),
}


def run(*args, env=None):
    subprocess.run(args, check=True, env=env, cwd=HERE)


def build(sdk, work, keystore, out):
    if not keystore.is_file() or not os.environ.get('PASTE3000_SIGN_PASS'):
        raise SystemExit('Provide a dedicated test keystore and PASTE3000_SIGN_PASS')
    signing_env = os.environ.copy()
    del os.environ['PASTE3000_SIGN_PASS']
    target = Path(os.environ['CARGO_TARGET_DIR']).resolve()
    bt = sdk / 'build-tools/35.0.0'
    env = os.environ.copy()
    for rust, clang in TARGETS.values():
        key = 'CARGO_TARGET_' + rust.upper().replace('-', '_')
        env[key + '_LINKER'] = str(sdk / 'ndk/bin/clang.exe')
        env[key + '_RUSTFLAGS'] = f'-C link-arg=--target={clang} -C link-arg=-Wl,-z,max-page-size=16384'
    run('cargo', 'build', '--locked', '--release', '--manifest-path', 'bridge/Cargo.toml',
        *(a for rust, _ in TARGETS.values() for a in ('--target', rust)), env=env)
    res = work / 'res/drawable-nodpi'
    res.mkdir(parents=True)
    shutil.copyfile(HERE.parent / 'public/logo.png', res / 'paste3000.png')
    for abi, (rust, _) in TARGETS.items():
        dest = work / 'jniLibs' / abi
        dest.mkdir(parents=True)
        name = 'libpaste3000_mobile.so'
        shutil.copyfile(target / rust / 'release' / name, dest / name)
    gradle = shutil.which('gradle.bat') or shutil.which('gradle')
    if not gradle:
        raise SystemExit('Gradle 8.11.1 and JDK 17 are required')
    # Only apksigner receives the signing environment. Gradle never reads the test key.
    run(gradle, '--no-daemon', '--project-cache-dir', work / 'cache',
        '-Pstage=' + str(work), 'assembleRelease', env=env)
    unsigned, = (work / 'build/outputs/apk/release').glob('*-unsigned.apk')
    aligned = work / 'aligned.apk'
    run(bt / 'zipalign.exe', '-P', '16', '4', unsigned, aligned)
    signed = work / 'signed.apk'
    run('java', '-jar', bt / 'lib/apksigner.jar', 'sign', '--ks', keystore, '--ks-key-alias', 'paste3000-test',
        '--ks-pass', 'env:PASTE3000_SIGN_PASS', '--v4-signing-enabled', 'false', '--out', signed, aligned,
        env=signing_env)
    verify(signed, sdk, work / 'verify')
    out.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(signed, out)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    for name in ('sdk', 'temp', 'keystore', 'out'):
        parser.add_argument('--' + name, type=Path, required=True)
    args = parser.parse_args()
    with TemporaryDirectory(dir=args.temp) as tmp:
        build(args.sdk.resolve(), Path(tmp).resolve(), args.keystore.resolve(), args.out.resolve())
