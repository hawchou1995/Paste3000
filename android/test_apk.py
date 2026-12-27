"""Verify the installable APK, including ELF and ZIP memory mapping alignment."""
import hashlib
import re
import subprocess
import sys
import zipfile
from pathlib import Path

ABIS = {'arm64-v8a': 'AArch64', 'armeabi-v7a': 'ARM', 'x86_64': 'X86-64'}


def require(valid, reason):
    if not valid:
        raise ValueError(reason)


def verify(apk, sdk, work):
    require(apk.is_file(), 'missing signed companion APK')
    bt = sdk / 'build-tools/35.0.0'
    def run(*args):
        return subprocess.check_output(args, text=True, encoding='utf-8', errors='replace')
    result = run('java', '-jar', bt / 'lib/apksigner.jar', 'verify', '--verbose', '--print-certs', apk)
    require('Verified using v2 scheme (APK Signature Scheme v2): true' in result and
            'Number of signers: 1' in result, 'single APK v2 signature required')
    run(bt / 'zipalign.exe', '-c', '-P', '16', '4', apk)
    metadata = run(bt / 'aapt.exe', 'dump', 'badging', apk)
    for marker in ["package: name='app.paste3000.companion'", "versionName='0.6.0-alpha.30'",
                   "versionCode='600031'", "sdkVersion:'26'", "targetSdkVersion:'35'",
                   "launchable-activity: name='app.paste3000.companion.MainActivity'"]:
        require(marker in metadata, 'wrong manifest: ' + marker)
    permissions = run(bt / 'aapt.exe', 'dump', 'permissions', apk)
    requested = set(re.findall(r"uses-permission[^:]*: name='([^']+)'", permissions))
    required = {'android.permission.' + p for p in ('INTERNET', 'ACCESS_NETWORK_STATE', 'RECEIVE_BOOT_COMPLETED')}
    private = 'app.paste3000.companion.DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION'
    require(requested - {private} == required, 'unexpected permission set: ' + str(sorted(requested)))
    manifest = run(bt / 'aapt.exe', 'dump', 'xmltree', apk, 'AndroidManifest.xml')
    require('app.paste3000.companion.SyncJob' in manifest and 'android.permission.BIND_JOB_SERVICE' in manifest,
            'system JobService missing')
    require('networkSecurityConfig' not in manifest and 'SyncE2E' not in manifest and 'GuestFixtures' not in manifest,
            'guest code or test trust leaked into the release')
    with zipfile.ZipFile(apk) as z:
        names = z.namelist()
        require(len(names) == len(set(names)) and z.testzip() is None, 'invalid ZIP')
        require({'classes.dex', 'AndroidManifest.xml', 'resources.arsc'} <= set(names), 'missing runtime files')
        dex = b''.join(z.read(n) for n in names if re.fullmatch(r'classes[0-9]*[.]dex', n))
        for cls in ('SyncJob', 'DeviceSync', 'DeltaCodec', 'SyncQueue', 'DriveLogin', 'DriveObjects', 'HttpObjects'):
            require(('Lapp/paste3000/companion/' + cls + ';').encode() in dex, 'missing ' + cls)
        require(b'GuestFixtures;' not in dex and b'SyncE2E;' not in dex, 'test implementation packaged')
        require({n for n in names if n.startswith('lib/')} ==
                {f'lib/{abi}/libpaste3000_mobile.so' for abi in ABIS}, 'ABI mismatch')
        require(not any(n.lower().endswith(('.jks', '.p12', '.pem', '.keystore', '.key')) for n in names), 'signing material')
        work.mkdir(parents=True, exist_ok=True)
        for abi, machine in ABIS.items():
            name = f'lib/{abi}/libpaste3000_mobile.so'
            require(z.getinfo(name).compress_type == zipfile.ZIP_STORED, 'compressed native code')
            lib = work / (abi + '.so')
            lib.write_bytes(z.read(name))
            details = run(sdk / 'ndk/bin/llvm-readelf.exe', '-h', '-l', '--dyn-syms', '-W', lib)
            require(machine.lower() in details.lower() and all('Java_app_paste3000_companion_' + entry in details
                    for entry in ('Snapshot_transform', 'DeltaCodec_deltaName', 'DeltaCodec_transform')), 'JNI missing')
            loads = [int(line.split()[-1], 16) for line in details.splitlines() if line.strip().startswith('LOAD ')]
            require(loads and min(loads) >= 16384, 'ELF alignment')
    print('Verified 1 signer, API 26-35, 3 Android permissions, JobService, 3 ABIs, 16 KiB ZIP/ELF, snapshot and delta JNI')
    print(re.search(r'Signer #1 certificate SHA-256 digest: [a-f0-9]+', result).group())
    print('APK SHA-256', hashlib.sha256(apk.read_bytes()).hexdigest(), apk.stat().st_size)


if __name__ == '__main__':
    verify(*(Path(arg) for arg in sys.argv[1:]))
