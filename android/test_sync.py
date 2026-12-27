"""Offline Android/JNI contract tests. Only the pinned JSON test dependency may be fetched."""
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import urllib.request

HERE = Path(__file__).resolve().parent
BASE = 'app/paste3000/companion'
JSON_SHA = '3ea61b2a06e31edf1c91134fe9106b0ebb16628be169f3db75bc7a2b06b45796'


def run(*cmd, capture=False):
    return subprocess.run(cmd, cwd=HERE, check=True, text=True, encoding='utf-8',
                          stdout=subprocess.PIPE if capture else None).stdout


def main(work):
    sdk = Path(os.environ['ANDROID_HOME'])
    jar = sdk / 'platforms/android-35/android.jar'
    target = Path(os.environ['CARGO_TARGET_DIR']).resolve() / 'release'
    out = work / 'contracts'
    out.mkdir(parents=True, exist_ok=True)
    json_jar = work / 'json.jar'
    if not json_jar.is_file():
        url = 'https://repo.maven.apache.org/maven2/org/json/json/20250517/json-20250517.jar'
        with urllib.request.urlopen(url, timeout=40) as src:
            json_jar.write_bytes(src.read(256 * 1024))
    if hashlib.sha256(json_jar.read_bytes()).hexdigest() != JSON_SHA:
        raise ValueError('Unexpected org.json test dependency')
    run(sys.executable, '-B', HERE / 'test_job.py', work)
    run(sys.executable, '-B', HERE / 'test_sync_callbacks.py', work)
    run('cargo', 'build', '--release', '--locked', '--manifest-path', 'bridge/Cargo.toml',
        '--lib', '--example', 'interop')
    cp = os.pathsep.join(map(str, (out, json_jar, jar)))
    classes = ['SyncQueue', 'SyncVault', 'SyncTransport', 'HttpObjects', 'DriveObjects', 'DeltaCodec']
    tests = ['HttpObjectsTest', 'DriveObjectsTest', 'SyncVaultTest', 'SyncQueueTest', 'DeltaInterop']
    run('javac', '--release', '8', '-encoding', 'UTF-8', '-cp', cp, '-d', out,
        *(HERE / 'src' / BASE / (n + '.java') for n in classes),
        *(HERE / 'test' / BASE / (n + '.java') for n in tests))
    java = ['java', '-Djava.library.path=' + str(target), '-cp', cp]
    for name in tests[:-1]:
        run(*java, 'app.paste3000.companion.' + name)
    peer = target / 'examples' / ('interop.exe' if os.name == 'nt' else 'interop')
    desktop = run(peer, capture=True).strip()
    result = run(*java, 'app.paste3000.companion.DeltaInterop', desktop, capture=True)
    for line in result.splitlines():
        if line.startswith('PASS '):
            print(line)
    mobile, = [s.split()[1] for s in result.splitlines() if s.startswith('MOBILE_WIRE ')]
    run(peer, mobile)


if __name__ == '__main__':
    main(Path(sys.argv[1]).resolve())
