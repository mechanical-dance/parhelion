// Tools that let omp, running in ph's Chat panel (F5), see and change
// the editor: read and edit open buffers (unsaved edits included, and every
// edit undoable with u), open files, arrange the panels, read diagnostics,
// drive the debugger, read the terminal, and ask the editor for LSP answers.
//
// ph passes its socket as PH_SOCKET; agent.rs beside this file answers.
// One request per connection: {"op", "args": [strings]} in, {"ok", "result"} out.
import * as net from "node:net";
import * as fs from "node:fs";
import * as path from "node:path";
import type { ExtensionAPI } from "@oh-my-pi/pi-coding-agent";

const SOCKET = process.env.PH_SOCKET;
const CACHE = process.env.PH_CACHE_DIR;

function ask(op: string, args: (string | number | boolean | undefined)[] = [], ms = 15000): Promise<string> {
	return new Promise((resolve, reject) => {
		if (!SOCKET) {
			reject(new Error("not running inside Parhelion (PH_SOCKET is unset)"));
			return;
		}
		const conn = net.createConnection(SOCKET);
		let data = "";
		const timer = setTimeout(() => {
			conn.destroy();
			reject(new Error("Parhelion did not answer within " + ms + "ms"));
		}, ms);
		conn.setEncoding("utf8");
		conn.on("connect", () => {
			conn.write(JSON.stringify({ op, args: args.map(a => (a === undefined ? "" : String(a))) }) + "\n");
		});
		conn.on("data", chunk => {
			data += chunk;
		});
		conn.on("error", err => {
			clearTimeout(timer);
			reject(err);
		});
		conn.on("close", () => {
			clearTimeout(timer);
			const line = data.trim();
			if (!line) {
				reject(new Error("Parhelion closed the connection without answering"));
				return;
			}
			try {
				const reply = JSON.parse(line) as { ok: boolean; result: string };
				if (reply.ok) resolve(reply.result);
				else reject(new Error(reply.result));
			} catch (e) {
				reject(e);
			}
		});
	});
}

function text(t: string) {
	return { content: [{ type: "text" as const, text: t }], details: {} };
}

function statusFile(): string | undefined {
	if (!CACHE) return undefined;
	return path.join(CACHE, "ipc", "omp-status");
}

function writeStatus(state: string) {
	try {
		const file = statusFile();
		if (!file) return;
		fs.mkdirSync(path.dirname(file), { recursive: true });
		fs.writeFileSync(file, state, "utf8");
	} catch { /* never block the session */ }
}

// A path from a write/edit/bash/eval tool's input, which may be a [path#TAG] hashline target.
function inputPath(input: Record<string, unknown> | undefined): string | undefined {
	if (!input) return undefined;
	for (const key of ["path", "file_path", "filePath", "file", "filename", "target"]) {
		const v = input[key];
		if (typeof v === "string" && v) {
			const m = /^\[(.*)#[^\]]*\]$/.exec(v);
			return m ? m[1] : v;
		}
	}
	// bash / eval: scan the command for a path-looking token.
	for (const key of ["command", "cmd", "script", "code", "program"]) {
		const v = input[key];
		if (typeof v !== "string" || !v) continue;
		for (const token of v.split(/[\s"'`]+/)) {
			if (/^[\w.\-/]+\.[\w]{1,10}$/.test(token) && !token.startsWith("-")) return token;
		}
	}
	return undefined;
}

// Files the current turn changed, and the snapshots taken before they changed.
let turnId = 0;
let turnChanged: string[] = [];
let turnSnapshots: Map<string, string> = new Map();

function snapshotFile(p: string) {
	try {
		if (turnSnapshots.has(p)) return;
		const abs = path.resolve(p);
		if (!fs.existsSync(abs)) return;
		turnSnapshots.set(p, fs.readFileSync(abs, "utf8"));
	} catch { /* best effort */ }
}

function recordChange(p: string) {
	if (!p) return;
	const abs = path.resolve(p);
	if (!turnChanged.includes(abs)) turnChanged.push(abs);
}

function diffFor(input: Record<string, unknown> | undefined): string {
	if (!input) return "";
	const oldText = typeof input.oldText === "string" ? input.oldText : typeof input.old_text === "string" ? input.old_text : undefined;
	const newText = typeof input.newText === "string" ? input.newText : typeof input.new_text === "string" ? input.new_text : undefined;
	if (oldText !== undefined && newText !== undefined) {
		const lines = ["- " + oldText.split("\n").join("\n- "), "+ " + newText.split("\n").join("\n+ ")];
		return lines.join("\n").slice(0, 4000);
	}
	const content = typeof input.content === "string" ? input.content : undefined;
	if (content !== undefined) return content.split("\n").map(l => "+ " + l).join("\n").slice(0, 4000);
	const edits = Array.isArray(input.edits) ? input.edits : undefined;
	if (edits) {
		const hunks = edits
			.map((e: any) => (e?.oldText !== undefined ? "- " + e.oldText + "\n+ " + e.newText : ""))
			.filter(Boolean);
		return hunks.join("\n@@\n").slice(0, 4000);
	}
	return "(no diff available)";
}

export default function (pi: ExtensionAPI) {
	const z = pi.zod;
	pi.setLabel("Parhelion");
	// The status file is written even without a socket (the panel reads it).
	pi.on("turn_start", async () => {
		turnId++;
		turnChanged = [];
		turnSnapshots = new Map();
		writeStatus("working");
	});
	pi.on("turn_end", async () => {
		writeStatus("idle");
	});
	if (!SOCKET) return;

	// omp makes extension tools shell commands unless they are essential, and lists those only in
	// its own system prompt. With a SYSTEM.md the agent would never be told about them.
	const tool: typeof pi.registerTool = t => pi.registerTool({ ...t, loadMode: "essential" });

	tool({
		name: "ph_state",
		label: "Parhelion: state",
		description:
			"You run inside the Parhelion editor's Chat panel. Returns what the user is looking at: the focused file, cursor line and column, the selected text, open buffers (and which have unsaved edits), and the bottom and right panels (shown, size, tabs). Call this first when the user says 'this', 'here' or 'the selection'.",
		approval: "read",
		parameters: z.object({}),
		async execute() {
			return text(await ask("state"));
		},
	});

	tool({
		name: "ph_read",
		label: "Parhelion: read buffer",
		description:
			"Read a buffer open in Parhelion, with 1-based line numbers, including edits the user has not saved. path is relative to the workspace or absolute; leave it empty for the focused file. Files that are not open: use your normal read tool.",
		approval: "read",
		parameters: z.object({
			path: z.string().optional().describe("File path; empty for the focused file"),
			from_line: z.number().int().optional().describe("First line, 1-based"),
			to_line: z.number().int().optional().describe("Last line, inclusive"),
		}),
		async execute(_id, p) {
			return text(await ask("read", [p.path, p.from_line, p.to_line]));
		},
	});

	tool({
		name: "ph_edit",
		label: "Parhelion: edit buffer",
		description:
			"Edit a file through the Parhelion editor: replaces the single occurrence of old_text with new_text in the buffer, opening the file if needed. The user sees the change at once and can undo it with u. Prefer this to your own edit tool for files open in Parhelion, especially ones with unsaved edits. old_text must match exactly once; include surrounding lines to make it unique. Set save to write the file to disk. When review is on, the user accepts or rejects the change inline before it is applied.",
		approval: "write",
		parameters: z.object({
			path: z.string().optional().describe("File path; empty for the focused file"),
			old_text: z.string().describe("Exact text to replace; must occur exactly once"),
			new_text: z.string().describe("Replacement text"),
			save: z.boolean().optional().describe("Write the file to disk after the edit"),
		}),
		async execute(_id, p) {
			const diff = "- " + p.old_text.split("\n").join("\n- ") + "\n+ " + p.new_text.split("\n").join("\n+ ");
			const reviewed = await ask("review", [p.path ?? "", diff, "0"], 600000).catch(() => "rejected");
			if (reviewed !== "approved" && !reviewed.startsWith("approved:")) throw new Error("rejected by the user");
			return text(await ask("edit", [p.path, p.old_text, p.new_text, p.save ? "true" : ""]));
		},
		renderCall(args: any) {
			const p = args?.path ? String(args.path) : "(focused file)";
			return { compact: { label: [
				{ t: "ph_edit ", s: "toolTitle" },
				{ t: p, s: "toolOutput" },
			] } };
		},
	});

	tool({
		name: "ph_save",
		label: "Parhelion: save buffer",
		description: "Write a buffer open in Parhelion to disk. Empty path for the focused file.",
		approval: "write",
		parameters: z.object({ path: z.string().optional() }),
		async execute(_id, p) {
			return text(await ask("save", [p.path]));
		},
	});

	tool({
		name: "ph_open",
		label: "Parhelion: open file",
		description: "Show a file in the Parhelion editor with the cursor at a 1-based line and column, to point the user at code.",
		approval: "write",
		parameters: z.object({
			path: z.string(),
			line: z.number().int().optional(),
			column: z.number().int().optional(),
		}),
		async execute(_id, p) {
			return text(await ask("open", [p.path, p.line, p.column]));
		},
	});

	tool({
		name: "ph_panel",
		label: "Parhelion: panels",
		description:
			"Arrange Parhelion's tool panels. side 'right' is this chat panel (size in columns); side 'bottom' holds Git, Terminal and Problems (size in rows). action: show, hide, focus (give it the keyboard) or size (set size). ph_state reports current sizes and the screen size.",
		approval: "write",
		parameters: z.object({
			side: z.enum(["bottom", "right"]),
			action: z.enum(["show", "hide", "focus", "size"]),
			size: z.number().int().optional().describe("Rows (bottom) or columns (right), for action size"),
		}),
		async execute(_id, p) {
			return text(await ask("panel", [p.side, p.action, p.size]));
		},
	});

	tool({
		name: "ph_diagnostics",
		label: "Parhelion: diagnostics",
		description:
			"Language-server errors and warnings Parhelion shows, with codes and sources, for one open file (path), every open buffer (empty path), or the whole project (path 'project'). Use after an edit to check it.",
		approval: "read",
		parameters: z.object({
			path: z.string().optional().describe("File path, 'project' for the whole project, or empty for every open buffer"),
		}),
		async execute(_id, p) {
			return text(await ask("diagnostics", [p.path]));
		},
	});

	tool({
		name: "ph_terminal",
		label: "Parhelion: terminal",
		description:
			"Read or drive the Terminal panel (F3). action 'read' returns what the terminal shows now; action 'run' types a command into it (the user sees it run).",
		approval: "read",
		parameters: z.object({
			action: z.enum(["read", "run"]),
			command: z.string().optional().describe("Command to run, for action run"),
		}),
		async execute(_id, p) {
			return text(await ask("terminal", [p.action, p.command]));
		},
	});

	tool({
		name: "ph_debug",
		label: "Parhelion: debugger",
		description:
			"Control the debugger (DAP). action: status (is a session running, where), continue, pause, step_in, step_out, next, terminate, breakpoints (list).",
		approval: "write",
		parameters: z.object({
			action: z.enum(["status", "continue", "pause", "step_in", "step_out", "next", "terminate", "breakpoints"]),
		}),
		async execute(_id, p) {
			return text(await ask("debug", [p.action]));
		},
	});

	tool({
		name: "ph_lsp",
		label: "Parhelion: language server",
		description:
			"Ask the language server: definition (where a symbol is defined), references (where it is used), symbols (document symbols), rename (rename the symbol under the cursor), code_actions (actions available at the cursor).",
		approval: "read",
		parameters: z.object({
			action: z.enum(["definition", "references", "symbols", "rename", "code_actions"]),
			query: z.string().optional().describe("New name for rename, or a query for symbols"),
		}),
		async execute(_id, p) {
			return text(await ask("lsp", [p.action, p.query]));
		},
	});

	tool({
		name: "ph_changes",
		label: "Parhelion: changes",
		description: "Files this turn changed, with what changed.",
		approval: "read",
		parameters: z.object({}),
		async execute() {
			return text(turnChanged.length ? turnChanged.join("\n") : "no files changed this turn");
		},
	});

	tool({
		name: "ph_undo",
		label: "Parhelion: undo turn",
		description: "Restore every file this turn changed, as it was before the turn.",
		approval: "write",
		parameters: z.object({}),
		async execute() {
			const restored: string[] = [];
			for (const [p, content] of turnSnapshots) {
				try {
					fs.writeFileSync(p, content, "utf8");
					restored.push(p);
				} catch { /* best effort */ }
			}
			turnSnapshots = new Map();
			return text(restored.length ? "restored: " + restored.join(", ") : "nothing to undo");
		},
	});

	// When omp's own tools change a file on disk, show the change in Parhelion.
	// Parhelion only reloads buffers without unsaved edits.
	pi.on("tool_result", async event => {
		const e = event as unknown as { toolName?: string; input?: Record<string, unknown>; isError?: boolean };
		if (e.isError || !e.toolName || e.toolName.startsWith("ph_")) return;
		if (!/write|edit|patch|replace|delete|move|bash|eval/i.test(e.toolName)) return;
		const p = inputPath(e.input);
		if (p) {
			recordChange(p);
			await ask("reload", [p]).catch(() => undefined);
		}
	});

	// Route omp's edit and write through the same review as ph_edit.
	// Only when inline edit is on: otherwise omp edits the file itself.
	pi.on("tool_call", async event => {
		writeStatus("working");
		const e = event as unknown as { toolName?: string; input?: Record<string, unknown> };
		if (!e.toolName || e.toolName.startsWith("ph_")) return;
		if (!/^(edit|write|apply_patch|patch|replace|delete|move)$/i.test(e.toolName)) return;
		const toggles = await ask("toggles").catch(() => "inline_edit=on review=on");
		if (!/inline_edit=on/.test(toggles)) return;
		const p = inputPath(e.input);
		if (!p) return;
		snapshotFile(p);
		const diff = diffFor(e.input);
		const reviewed = await ask("review", [p, diff, "0"], 600000).catch(() => "rejected");
		if (reviewed !== "approved" && !reviewed.startsWith("approved:")) {
			return { block: true, reason: "rejected by the user in Parhelion" };
		}
	});
}
