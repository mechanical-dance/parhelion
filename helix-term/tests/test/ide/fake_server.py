"""A language server for ph's tests.

Every "bad" is an error and every "meh" a warning. It offers to turn "bad" into "good", to
silence a line with "# noqa", and to fix all of them at once.
"""

import json
import sys
import time

documents = {}
# With "quiet" it has nothing to say and nothing to fix, like a server that only checks types.
quiet = sys.argv[1:] == ["quiet"]
# With "slow" it takes its time to start, and says everything twice.
slow = sys.argv[1:] == ["slow"]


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
    if quiet:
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
        send({"id": number, "result": {"capabilities": capabilities}})
    elif method == "textDocument/didOpen":
        uri = params["textDocument"]["uri"]
        documents[uri] = params["textDocument"]["text"]
        publish(uri)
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
