"""Isolated Android 35 test. Only system JobScheduler can initiate a device exchange."""
import argparse
import base64
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import ssl
import subprocess
import threading
import time

APP = 'app.paste3000.companion.guest'
USER = 'ci'
PASSWORD = 'ci-webdav-secret'


class Store:
    def __init__(self, auth):
        self.auth = auth
        self.objects = {}
        self.events = []
        self.online = True
        self.lock = threading.RLock()

    def record(self, method, path, status, size=0):
        with self.lock:
            self.events.append({'method': method, 'path': path,
                                'status': status, 'size': size})

    def count(self, method=None, path=None, status=None):
        with self.lock:
            return sum(1 for e in self.events
                       if (method is None or e['method'] == method)
                       and (path is None or e['path'] == path)
                       and (status is None or e['status'] == status))


class Handler(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'

    def _body(self):
        size = int(self.headers.get('Content-Length', '0'))
        return self.rfile.read(size) if size > 0 else b''

    def _send(self, code, body=b''):
        self.send_response(code)
        self.send_header('Content-Length', str(len(body)))
        self.send_header('Connection', 'close')
        self.close_connection = True
        self.end_headers()
        if body:
            self.wfile.write(body)

    def do_GET(self):
        store = self.server.store
        if self.headers.get('Authorization') != store.auth:
            self._send(403)
            return
        if not store.online:
            store.record('GET', self.path, 503)
            self._send(503)
            return
        with store.lock:
            data = store.objects.get(self.path)
        if data is None:
            store.record('GET', self.path, 404)
            self._send(404)
            return
        store.record('GET', self.path, 200, len(data))
        self._send(200, data)

    def do_PUT(self):
        store = self.server.store
        body = self._body()
        if not store.online:
            store.record('PUT', self.path, 503, len(body))
            self._send(503)
            return
        if (self.headers.get('Authorization') != store.auth
                or self.headers.get('If-None-Match') != '*'):
            store.record('PUT', self.path, 403, len(body))
            self._send(403)
            return
        if not body.startswith(b'PASTE3000DELTA1') or len(body) > 65536 or b'local-item' in body:
            self._send(400)
            return
        with store.lock:
            if self.path in store.objects:
                store.record('PUT', self.path, 412, len(body))
                self._send(412)
                return
            store.objects[self.path] = body
        store.record('PUT', self.path, 201, len(body))
        self._send(201)

    def log_message(self, *args):
        pass


def start_server(cert, key):
    auth = 'Basic ' + base64.b64encode((USER + ':' + PASSWORD).encode()).decode()
    store = Store(auth)
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(str(cert), str(key))
    httpd = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    httpd.store = store
    httpd.socket = ctx.wrap_socket(httpd.socket, server_side=True)
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    return httpd, store, httpd.server_address[1]


def adb(*args, check=True):
    result = subprocess.run(['adb', *map(str, args)], text=True, capture_output=True, timeout=60)
    if result.returncode and check:
        raise RuntimeError(result.stdout + result.stderr)
    return result.stdout.strip()


def action(op, **extras):
    cmd = ['shell', 'am', 'broadcast', '--user', '0', '-n', APP + '/app.paste3000.test.SyncE2E', '--es', 'op', op]
    for key, value in extras.items():
        cmd.extend(['--ei' if isinstance(value, int) else '--es', key, str(value)])
    response = adb(*cmd)
    match = re.search(r'result=27, data="?([A-Za-z0-9+/=]+)', response)
    if not match:
        raise AssertionError('guest operation ' + op + ' failed ' + response)
    data = base64.b64decode(match[1]).decode()
    return json.loads(data) if data.startswith(('{', '[')) else data


def require(ok, reason):
    if not ok:
        raise AssertionError(reason)


def until(condition, desc):
    end = time.monotonic() + 45
    while time.monotonic() < end:
        if condition():
            return
        time.sleep(0.4)
    raise AssertionError('Timeout: ' + desc)


def focused_activity(activities, windows, foreground):
    """Ignore task history. Require both a resumed activity and a focused window."""
    active = re.findall(r'(?m)^\s*(?:topResumedActivity|mResumedActivity)\s*[:=]\s*ActivityRecord\{[^\n}]*?\bu\d+\s+([^/\s}]+)/', activities)
    focused = re.findall(r'(?m)^\s*mCurrentFocus\s*=\s*Window\{[^\n}]*?\bu\d+\s+([^/\s}]+)/', windows)
    if not active or not focused:
        return False
    if foreground:
        return APP in active and APP in focused
    return APP not in active and APP not in focused and bool(set(active).intersection(focused))


def app_state(foreground):
    return focused_activity(adb('shell', 'dumpsys', 'activity', 'activities'),
                            adb('shell', 'dumpsys', 'window', 'windows'), foreground)


def kick():
    msg = adb('shell', 'cmd', 'jobscheduler', 'run', '-f', '--user', '0', APP, '20480')
    require('Running job' in msg, 'periodic job unavailable: ' + msg)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--work', type=Path, required=True)
    work = parser.parse_args().work
    if (os.getenv('GITHUB_ACTIONS') != 'true' or os.getenv('RUNNER_ENVIRONMENT') != 'github-hosted'
            or adb('shell', 'getprop', 'ro.kernel.qemu') != '1' or adb('shell', 'getprop', 'ro.build.version.sdk') != '35'):
        raise SystemExit('Disposable GitHub-hosted API 35 emulator required')
    apk, = (work / 'build/outputs/apk/debug').glob('*.apk')
    require('Success' in adb('install', '-r', '-t', apk), 'guest install')
    httpd, store, port = start_server(work / 'test-res/raw/guest_ca.pem', work / 'server.pem')
    reverse = 'tcp:' + str(port)
    adb('reverse', reverse, reverse)
    evidence = {}
    dismissal = 'not-started'
    try:
        # Exercise a normal open and dismissal. The shell-only receiver never starts an Activity.
        comp = APP + '/app.paste3000.companion.MainActivity'
        adb('shell', 'input', 'keyevent', 'KEYCODE_WAKEUP')
        adb('shell', 'wm', 'dismiss-keyguard')
        require('Status: ok' in adb('shell', 'am', 'start', '-W', '-n', comp), 'launch')
        until(lambda: app_state(True), 'main Activity in foreground')
        dismissal = 'back'
        adb('shell', 'input', 'keyevent', 'KEYCODE_BACK')
        # The soft keyboard may consume Back. Never mistake a missing window for a closed app.
        if not app_state(False):
            dismissal = 'back-then-home'
            adb('shell', 'input', 'keyevent', 'KEYCODE_HOME')
        until(lambda: app_state(False), 'another Activity owns focus')
        evidence['uiClosed'] = True
        store.online = False
        st = action('init', port=port)
        require(st['enabled'] and st['periodic'], 'persistent schedule absent')
        path = '/dav/p3-' + st['device'] + '-'
        st = action('send', item='local-item-1')
        require(st['pending'] == 1, 'queued before restart')
        kick()
        until(lambda: store.count('GET', path + '1.p3delta', 503) > 0, 'offline request')
        until(lambda: action('state')['result'] == 2, 'offline status persisted')
        st = action('state')
        require(st['pending'] == 1 and not store.count('PUT'), 'offline queue')
        evidence['offlineRetained'] = True
        adb('shell', 'am', 'kill', '--user', '0', APP)
        until(lambda: not adb('shell', 'pidof', APP, check=False), 'process reclamation')
        store.online = True
        kick()
        until(lambda: store.count('GET', path + '1.p3delta', 200) > 0, 'upload and readback without UI')
        new_pid = adb('shell', 'pidof', APP, check=False)
        require(new_pid and str(st['pid']) not in new_pid.split(), 'system must restart the process')
        until(lambda: action('state')['pending'] == 0, 'upload acknowledged')
        require(store.count('PUT', path + '1.p3delta', 201) == 1, 'single delivery')
        evidence.update(restartedBySystem=True, sentOnce=True)
        peer_name = action('seed', seq=1, item='peer-item-1')
        kick()
        until(lambda: store.count('GET', '/dav/' + peer_name, 200) > 0, 'background download')
        until(lambda: action('state')['incoming'] == 1, 'inbox checkpoint')
        require(action('state')['peerNext'] == 1, 'cursor before consent')
        require(action('review', seq=1) == ['peer-item-1'], 'preview text')
        st = action('finish', seq=1)
        require(st['peerNext'] == 2 and not st['incoming'], 'review cursor')
        evidence['receivedAndReviewed'] = True
        action('pause')
        st = action('send', item='local-item-2')
        require(st['pending'] == 1 and not st['enabled'] and not st['periodic'] and not st['kick'], 'pause must unschedule both jobs')
        require(not store.count('PUT', path + '2.p3delta'), 'no upload while paused')
        evidence['pauseCancelledJobs'] = True
        st = action('resume')
        require(st['enabled'] and st['periodic'], 'resume schedule')
        # No forced job here: check the real one-off scheduler path.
        until(lambda: store.count('GET', path + '2.p3delta', 200) > 0, 'automatic delivery on resume')
        until(lambda: action('state')['pending'] == 0, 'second acknowledgement')
        require(store.count('PUT', path + '2.p3delta', 201) == 1, 'one upload after resume')
        require(app_state(False), 'activity unexpectedly returned to foreground')
        evidence.update(resumedWithoutForce=True, api=35)
        print('PASS Android background sync', json.dumps(evidence))
    finally:
        (work / 'guest.json').write_text(json.dumps({'checks': evidence, 'dismissal': dismissal, 'http': [
            {k: e[k] for k in ('method', 'status', 'size')} for e in store.events]}, indent=2), encoding='utf-8')
        adb('reverse', '--remove', reverse, check=False)
        httpd.shutdown()
        adb('uninstall', APP, check=False)


if __name__ == '__main__':
    main()
