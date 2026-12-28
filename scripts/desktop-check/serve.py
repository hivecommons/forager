#!/usr/bin/env python3
"""The runner's side of the desktop check: what the virtual machine talks to.

The machine reaches this server at http://10.0.2.2:<port> (QEMU's user
network). It fetches the bundle and the guest script from it, sends its
results back, and asks for screenshots and key presses, which this server
passes to QEMU over its control socket (QMP), as a person at the machine's
screen and keyboard would do them.

  GET /files/<name>    a file of --files
  PUT /upload/<name>   keep the body as <name> in --out
  GET /shot/<name>     take a screenshot of the machine's screen
  GET /key/<key>       press one key (a QEMU key name such as esc or ret)
  GET /mark/<text>     note the progress in the job log
  GET /done            the guest script has finished
"""
import argparse
import http.server
import json
import pathlib
import re
import socket
import sys
import threading
import time

NAME = re.compile(r'^[A-Za-z0-9][A-Za-z0-9._-]{0,80}$')
UPLOAD_LIMIT = 64 * 1024 * 1024
QMP_TIMEOUT_SECONDS = 30
qmp_lock = threading.Lock()


def qmp(sock_path, command, arguments=None):
    """Run one command on QEMU's control socket and return its answer."""
    with qmp_lock, socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(QMP_TIMEOUT_SECONDS)
        sock.connect(sock_path)
        reader = sock.makefile('r')
        reader.readline()  # the greeting
        for request in ({'execute': 'qmp_capabilities'},
                        {'execute': command, 'arguments': arguments or {}}):
            sock.sendall((json.dumps(request) + '\n').encode())
            while True:
                answer = json.loads(reader.readline())
                if 'return' in answer or 'error' in answer:
                    break
        return answer


def screenshot(args, name):
    shots = args.out / 'screens'
    shots.mkdir(parents=True, exist_ok=True)
    number = len(list(shots.glob('*.png'))) + 1
    path = shots / f'{number:02d}-{name}.png'
    answer = qmp(str(args.qmp), 'screendump', {'filename': str(path), 'format': 'png'})
    return path.name if 'return' in answer else None


class Handler(http.server.BaseHTTPRequestHandler):
    args = None

    def log_message(self, fmt, *values):
        pass

    def reply(self, status, body=b''):
        self.send_response(status)
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def parts(self):
        parts = self.path.strip('/').split('/')
        if len(parts) == 2 and not NAME.match(parts[1]):
            return [None]
        return parts

    def do_GET(self):
        parts = self.parts()
        stamp = time.strftime('%H:%M:%S')
        if parts == ['done']:
            (self.args.out / 'done').touch()
            print(f'{stamp} the guest script has finished', flush=True)
            return self.reply(200)
        if len(parts) != 2:
            return self.reply(404)
        kind, name = parts
        if kind == 'files':
            path = self.args.files / name
            if not path.is_file():
                return self.reply(404)
            self.send_response(200)
            self.send_header('Content-Length', str(path.stat().st_size))
            self.end_headers()
            with path.open('rb') as source:
                while chunk := source.read(1 << 20):
                    self.wfile.write(chunk)
            return None
        if kind == 'shot':
            taken = screenshot(self.args, name)
            print(f'{stamp} screenshot {taken}', flush=True)
            return self.reply(200 if taken else 500)
        if kind == 'key':
            answer = qmp(str(self.args.qmp), 'send-key',
                         {'keys': [{'type': 'qcode', 'data': name}]})
            return self.reply(200 if 'return' in answer else 500)
        if kind == 'mark':
            print(f'{stamp} guest: {name}', flush=True)
            with (self.args.out / 'progress.log').open('a') as log:
                log.write(f'{stamp} {name}\n')
            return self.reply(200)
        return self.reply(404)

    def do_PUT(self):
        parts = self.parts()
        length = int(self.headers.get('Content-Length', '-1'))
        if len(parts) != 2 or parts[0] != 'upload' or not 0 <= length <= UPLOAD_LIMIT:
            return self.reply(400)
        (self.args.out / parts[1]).write_bytes(self.rfile.read(length))
        return self.reply(201)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--files', type=pathlib.Path, required=True)
    parser.add_argument('--out', type=pathlib.Path, required=True)
    parser.add_argument('--qmp', type=pathlib.Path, required=True)
    parser.add_argument('--port', type=int, default=8000)
    parser.add_argument('--shot', help='take one screenshot with this name and exit')
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    if args.shot:
        sys.exit(0 if screenshot(args, args.shot) else 1)
    Handler.args = args
    http.server.ThreadingHTTPServer(('127.0.0.1', args.port), Handler).serve_forever()


if __name__ == '__main__':
    main()
