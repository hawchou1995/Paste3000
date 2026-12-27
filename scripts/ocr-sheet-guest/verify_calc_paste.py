"""Real LibreOffice Calc clipboard paste evidence via a private UNO instance.

Executed with Windows LibreOffice's bundled python.exe (has `uno`), never with
TSV parsed directly. Reads A1:C4 cell strings, cell types and merged ranges.
"""
import argparse
import ctypes
import json
import os
import re
import subprocess
import time


STANDARD_FORMATS = {
    1: "CF_TEXT", 2: "CF_BITMAP", 3: "CF_METAFILEPICT", 4: "CF_SYLK",
    5: "CF_DIF", 6: "CF_TIFF", 7: "CF_OEMTEXT", 8: "CF_DIB",
    9: "CF_PALETTE", 10: "CF_PENDATA", 11: "CF_RIFF", 12: "CF_WAVE",
    13: "CF_UNICODETEXT", 14: "CF_ENHMETAFILE", 15: "CF_HDROP",
    16: "CF_DIBV5", 17: "CF_OWNERDISPLAY",
}


def clipboard_formats():
    user32 = ctypes.windll.user32
    if not user32.OpenClipboard(None):
        raise RuntimeError("OpenClipboard failed: " + str(ctypes.get_last_error()))
    formats = []
    try:
        fmt = 0
        while True:
            fmt = user32.EnumClipboardFormats(fmt)
            if not fmt:
                break
            buf = ctypes.create_unicode_buffer(256)
            length = user32.GetClipboardFormatNameW(fmt, buf, 256)
            formats.append({"id": fmt, "name": buf.value if length else STANDARD_FORMATS.get(fmt, str(fmt))})
    finally:
        user32.CloseClipboard()
    return formats


def cell_type_name(cell):
    try:
        value = cell.getType()
        raw = str(getattr(value, "value", value)).upper()
        found = re.search(r"[A-Z]+", raw)
        return found.group(0) if found else "UNKNOWN"
    except Exception:
        return "UNKNOWN"


def dedup_merges(merges):
    return [list(item) for item in sorted({tuple(item) for item in merges})]


def read_paste(local_ctx, port, formats, timeout, soffice):
    import uno

    resolver = local_ctx.ServiceManager.createInstanceWithContext(
        "com.sun.star.bridge.UnoUrlResolver", local_ctx)
    url = "uno:socket,host=127.0.0.1,port=%d;urp;StarOffice.ComponentContext" % port
    deadline = time.monotonic() + min(timeout, 30)
    while True:
        try:
            ctx = resolver.resolve(url)
            break
        except Exception:
            if time.monotonic() >= deadline:
                raise RuntimeError("UNO bridge did not become ready")
            time.sleep(0.25)

    smgr = ctx.ServiceManager
    desktop = smgr.createInstanceWithContext("com.sun.star.frame.Desktop", ctx)
    hidden = uno.createUnoStruct("com.sun.star.beans.PropertyValue")
    hidden.Name = "Hidden"
    hidden.Value = False
    doc = desktop.loadComponentFromURL("private:factory/scalc", "_blank", 0, (hidden,))
    try:
        controller = doc.getCurrentController()
        sheet = doc.getSheets().getByIndex(0)
        controller.select(sheet.getCellRangeByName("A1"))
        dispatcher = smgr.createInstanceWithContext("com.sun.star.frame.DispatchHelper", ctx)
        dispatcher.executeDispatch(controller.getFrame(), ".uno:Paste", "", 0, ())

        grid, types, merges, flags = [], [], [], []
        deadline = time.monotonic() + 4
        while True:
            grid, types, merges, flags = [], [], [], []
            for r in range(4):
                grow, trow = [], []
                for c in range(3):
                    cell = sheet.getCellByPosition(c, r)
                    grow.append(cell.getString())
                    trow.append(cell_type_name(cell))
                    cursor = sheet.createCursorByRange(sheet.getCellRangeByPosition(c, r, c, r))
                    cursor.collapseToMergedArea()
                    mr = cursor.getRangeAddress()
                    span = [mr.StartRow, mr.StartColumn, mr.EndRow, mr.EndColumn]
                    is_merged = span != [r, c, r, c]
                    if is_merged:
                        merges.append(span)
                    flags.append({"cell": chr(65 + c) + str(r + 1), "is_merged": is_merged})
                grid.append(grow)
                types.append(trow)
            if any(grid[0]) or time.monotonic() >= deadline:
                break
            time.sleep(0.25)
        return {
            "paste_executed": True,
            "command": ".uno:Paste",
            "document": "private:factory/scalc",
            "range": "A1:C4",
            "grid": grid,
            "types": types,
            "merged_ranges": dedup_merges(merges),
            "merge_flags": flags,
            "clipboard_formats": formats,
            "clipboard_has_html": any("HTML" in f["name"].upper() for f in formats),
            "soffice": os.path.basename(soffice),
        }
    finally:
        try:
            doc.close(True)
            desktop.terminate()
        except Exception:
            pass


def main(argv=None):
    parser = argparse.ArgumentParser(description="Paste real system clipboard into a private LibreOffice Calc instance")
    parser.add_argument("--soffice", required=True)
    parser.add_argument("--port", required=True, type=int)
    parser.add_argument("--profile", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--timeout", type=int, default=45)
    args = parser.parse_args(argv)
    evidence = {"paste_executed": False, "command": ".uno:Paste", "range": "A1:C4"}
    proc = None
    try:
        formats = clipboard_formats()
        evidence["clipboard_formats"] = formats
        evidence["clipboard_has_html"] = any("HTML" in f["name"].upper() for f in formats)
        profile_url = os.path.abspath(args.profile).replace("\\", "/")
        if not profile_url.startswith("/"):
            profile_url = "/" + profile_url
        cmd = [
            args.soffice,
            "-env:UserInstallation=file://" + profile_url,
            "--norestore", "--nodefault", "--nologo", "--nofirststartwizard",
            "--accept=socket,host=127.0.0.1,port=%d;urp;StarOffice.ServiceManager" % args.port,
        ]
        proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        import uno  # noqa: F401  (bundled LibreOffice python required)
        local_ctx = uno.getComponentContext()
        evidence = read_paste(local_ctx, args.port, formats, args.timeout, args.soffice)
    except Exception as exc:
        evidence["paste_executed"] = False
        evidence["error"] = "%s: %s" % (type(exc).__name__, exc)
    finally:
        if proc is not None:
            try:
                proc.terminate()
                proc.wait(timeout=5)
            except Exception:
                try:
                    proc.kill()
                except Exception:
                    pass
    with open(args.out, "w", encoding="utf-8", newline="\n") as stream:
        json.dump(evidence, stream, ensure_ascii=False, indent=2)
    print("CALC_PASTE=" + ("ok" if evidence.get("paste_executed") else "failed: " + str(evidence.get("error"))))
    return 0 if evidence.get("paste_executed") else 2


if __name__ == "__main__":
    raise SystemExit(main())
