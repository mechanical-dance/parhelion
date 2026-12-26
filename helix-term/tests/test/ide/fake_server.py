"""A language server for ph's tests.

Every "bad" is an error and every "meh" a warning. It offers to turn "bad" into "good", to
silence a line with "# noqa", and to fix all of them at once.

By itself it publishes what it finds. With one of these it is asked instead, and only knows
the files it has been shown:

  pull       like a linter
  workspace  answers for every file at once, and never for one
  held       offers to answer for every file, and never does
  stuck      never answers
  crash      dies of the first question about a file whose name starts with "x"

With "dead" it doesn't even start.
"""

import json
import os
import pathlib
import sys
import time

documents = {}
# With "quiet" it has nothing to say and nothing to fix, like a server that only checks types.
quiet = sys.argv[1:] == ["quiet"]
# With "slow" it takes its time to start, and says everything twice.
slow = sys.argv[1:] == ["slow"]
asked = next(
    (a for a in sys.argv[1:] if a in ("pull", "workspace", "held", "stuck", "crash")), None
)
if sys.argv[1:] == ["dead"]:
    sys.exit(1)
# Where it writes down what it was shown and told, for the tests to read.
root = None


def note(what, uri=""):
    if asked and root:
        with open(os.path.join(root, ".fake-log"), "a") as log:
            log.write(f"{what} {uri.rsplit('/', 1)[-1]}".strip() + "\n")


def report(uri, text):
    return {"kind": "full", "items": problems(text)}


def everything():
    found = []
    for path in sorted(pathlib.Path(root).rglob("*.phws")):
        uri = path.as_uri()
        found.append({"uri": uri, "version": None, **report(uri, path.read_text())})
    return {"items": found}


def read():
    length = 0
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            sys.exit(0)
        if line == b"\r\n":
            break
        name, _, value = line.partition(b":")
        if name.lower() == b"content-length":
            length = int(value)
    return json.loads(sys.stdin.buffer.read(length))


def send(message):
    body = json.dumps({"jsonrpc": "2.0", **message}).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n%s" % (len(body), body))
    sys.stdout.buffer.flush()


def span(line, start, end):
    return {"start": {"line": line, "character": start}, "end": {"line": line, "character": end}}


def problems(text):
    found = []
    for number, line in enumerate(text.split("\n")):
        if "# noqa" in line:
            continue
        for word, severity, message in (("bad", 1, "this is bad"), ("meh", 2, "this is meh")):
            column = line.find(word)
            if column >= 0:
                # Columns count UTF-16 units unless the server says otherwise.
                column = len(line[:column].encode("utf-16-le")) // 2
                found.append(
                    {
                        "range": span(number, column, column + len(word)),
                        "severity": severity,
                        "source": "fake",
                        "message": message,
                    }
                )
    return found


def publish(uri):
    if quiet or asked:
        return
    send(
        {
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": uri, "diagnostics": problems(documents[uri]) * (2 if slow else 1)},
        }
    )


def actions(uri, asked, only):
    if quiet:
        return []
    lines = documents[uri].split("\n")
    if only and "source.fixAll" in only:
        edits = [
            {"range": span(n, 0, len(line)), "newText": line.replace("bad", "good")}
            for n, line in enumerate(lines)
            if "bad" in line
        ]
        return [{"title": "Fix all", "kind": "source.fixAll", "edit": {"changes": {uri: edits}}}]
    found = []
    number = asked["start"]["line"]
    for problem in problems(documents[uri]):
        if problem["range"]["start"]["line"] != number or problem["severity"] != 1:
            continue
        end = len(lines[number])
        found.append(
            {
                "title": "Say good instead",
                "kind": "quickfix",
                "edit": {"changes": {uri: [{"range": problem["range"], "newText": "good"}]}},
            }
        )
        found.append(
            {
                "title": "Disable this rule for the line",
                "kind": "quickfix",
                "edit": {"changes": {uri: [{"range": span(number, end, end), "newText": " # noqa"}]}},
            }
        )
    return found


while True:
    message = read()
    method, params, number = message.get("method"), message.get("params"), message.get("id")
    if method == "initialize":
        if slow:
            time.sleep(1.5)
        capabilities = {
            "textDocumentSync": 1,
            "codeActionProvider": {"codeActionKinds": ["quickfix", "source.fixAll"]},
        }
        if params.get("rootUri"):
            root = params["rootUri"].removeprefix("file://")
        if asked:
            capabilities["diagnosticProvider"] = {
                "interFileDependencies": False,
                "workspaceDiagnostics": asked in ("workspace", "held"),
            }
        send({"id": number, "result": {"capabilities": capabilities}})
    elif method == "textDocument/didOpen":
        uri = params["textDocument"]["uri"]
        documents[uri] = params["textDocument"]["text"]
        note("open", uri)
        publish(uri)
    elif method == "textDocument/didClose":
        uri = params["textDocument"]["uri"]
        documents.pop(uri, None)
        note("close", uri)
    elif method == "textDocument/diagnostic":
        uri = params["textDocument"]["uri"]
        if asked == "crash" and uri.rsplit("/", 1)[-1].startswith("x"):
            sys.exit(1)
        if asked in ("pull", "held", "crash"):
            send({"id": number, "result": report(uri, documents.get(uri, ""))})
    elif method == "workspace/diagnostic":
        note("workspace")
        if asked == "workspace":
            send({"id": number, "result": everything()})
    elif method == "$/cancelRequest":
        note("cancel")
    elif method == "textDocument/didChange":
        uri = params["textDocument"]["uri"]
        documents[uri] = params["contentChanges"][-1]["text"]
        publish(uri)
    elif method == "textDocument/codeAction":
        uri = params["textDocument"]["uri"]
        only = params.get("context", {}).get("only")
        send({"id": number, "result": actions(uri, params["range"], only)})
    elif method == "exit":
        sys.exit(0)
    elif number is not None and method is not None:
        send({"id": number, "result": None})
