"""Browser acceptance test for the native workbench and external API."""
import json
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
from threading import Event, Thread
from urllib.error import HTTPError
from urllib.request import Request, urlopen

from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parents[2]
TOKEN = "a-local-token-used-by-hosted-test"
requested = Event()
release = Event()


class Source(BaseHTTPRequestHandler):
    def do_GET(self):
        requested.set()
        if not release.wait(12):
            self.send_error(504)
            return
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b'{"amount":25}')

    def log_message(self, *args):
        pass


def send(origin, route, data=None, authenticated=True, headers=None):
    request = Request(origin + route, data=None if data is None else json.dumps(data).encode())
    if authenticated:
        request.add_header("Authorization", f"Bearer {TOKEN}")
    if data is not None:
        request.add_header("Content-Type", "application/json")
    for name, value in (headers or {}).items():
        request.add_header(name, value)
    try:
        with urlopen(request, timeout=4) as response:
            return response.status, json.load(response)
    except HTTPError as error:
        return error.code, json.load(error)


def test(origin, upstream):
    options = {}
    if chromium := os.environ.get("LATTICE_CHROMIUM"):
        options = {
            "executable_path": chromium,
            "args": ["--in-process-gpu", "--use-gl=angle", "--use-angle=swiftshader"],
        }
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(**options)
        page = browser.new_page(viewport={"width": 1210, "height": 750})
        page.set_default_timeout(5000)
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.goto(origin)
        expect(page.locator("#return-value")).to_have_text("410")

        def jump(x, y):
            coordinates = page.get_by_role("textbox", name="跳转到坐标")
            coordinates.fill(f"({x}, {y})")
            coordinates.press("Enter")
            expect(page.locator(".inspector-coordinate")).to_have_text(f"({x}, {y})")

        jump(7, 9)
        page.get_by_role("button", name="打开编辑器", exact=True).click()
        editor = page.get_by_role("textbox", name="Virel 源代码")
        editor.fill(f'return workflow.json(workflow.httpGet("{upstream}")[1], ["amount"])')
        editor.press("Control+s")
        expect(page.locator("#feedback")).to_have_text("已保存源码")
        page.get_by_role("button", name="返回工作表").click()
        jump(7, 8)
        expect(page.get_by_role("button", name="复制地址")).to_be_visible()
        assert send(origin, "/api/v1/cells/7/8", authenticated=False)[0] == 401
        assert send(
            origin, "/_lattice/workbook", data={}, authenticated=False,
            headers={"Origin": "https://foreign.example", "X-Lattice-Workbook": "1"},
        )[0] == 403
        code, run = send(origin, "/api/v1/programs/7/8/runs", {"amount": 23})
        assert code == 202 and requested.wait(5), run
        expect(page.locator("#program-state")).to_have_text("等待 (7, 9)")
        expect(page.get_by_role("complementary")).to_contain_text("外部接口")
        jump(3, 3)
        cell = page.get_by_role("textbox", name="单元格内容")
        expect(cell).to_have_value("120")
        cell.fill("130")
        cell.press("Enter")
        expect(page.locator("#feedback")).to_contain_text("自动运行 2 次")
        jump(7, 8)
        release.set()
        expect(page.locator("#program-state")).to_have_text("成功")
        expect(page.locator("#return-value")).to_have_text("575")
        _, finished = send(origin, f"/api/v1/runs/{run['id']}")
        assert finished["result"] == {"kind": "number", "value": "575"}, finished
        page.reload()
        expect(page.locator("#return-value")).to_have_text("420")
        jump(7, 8)
        expect(page.locator("#return-value")).to_have_text("575")
        assert not errors, errors
        browser.close()


if __name__ == "__main__":
    binary = Path(os.environ.get("LATTICE_HOST_BINARY", ROOT / "target/debug/lattice"))
    with ThreadingHTTPServer(("127.0.0.1", 0), Source) as mock, subprocess.Popen(
        [str(binary), "serve", "127.0.0.1:0"],
        cwd=ROOT,
        env={**os.environ, "LATTICE_API_TOKEN": TOKEN},
        stdout=subprocess.PIPE,
        text=True,
    ) as process:
        source = Thread(target=mock.serve_forever, daemon=True)
        source.start()
        try:
            origin = process.stdout.readline().strip().removeprefix("Lattice workbook: ")
            assert origin.startswith("http://127.0.0.1:"), origin
            test(origin, f"http://127.0.0.1:{mock.server_port}/value")
            print("Hosted workbook/API browser test passed")
        finally:
            release.set()
            process.terminate()
            mock.shutdown()
