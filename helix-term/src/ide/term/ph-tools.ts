// Tools that let omp, running in ph's Chat panel (F5), see and change
// the editor: read and edit open buffers (unsaved edits included, and every
// edit undoable with u), open files, arrange the panels, read diagnostics.
//
// ph passes its socket as PH_SOCKET; agent.rs beside this file answers.
// One request per connection: {"op", "args": [strings]} in, {"ok", "result"} out.
import * as net from "node:net";
import type { ExtensionAPI } from "@oh-my-pi/pi-coding-agent";

const SOCKET = process.env.PH_SOCKET;

function ask(op: string, args: (string | number | boolean | undefined)[] = []): Promise<string> {
	return new Promise((resolve, reject) => {
		if (!SOCKET) {
			reject(new Error("not running inside Parhelion (PH_SOCKET is unset)"));
			return;
		}
		const conn = net.createConnection(SOCKET);
		let data = "";
		const timer = setTimeout(() => {
			conn.destroy();
			reject(new Error("Parhelion did not answer within 15s"));
		}, 15000);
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

// A path from a write/edit tool's input, which may be a [path#TAG] hashline target.
function inputPath(input: Record<string, unknown> | undefined): string | undefined {
	if (!input) return undefined;
	for (const key of ["path", "file_path", "filePath", "file"]) {
		const v = input[key];
		if (typeof v === "string" && v) {
			const m = /^\[(.*)#[^\]]*\]$/.exec(v);
			return m ? m[1] : v;
		}
	}
	return undefined;
}

export default function (pi: ExtensionAPI) {
	const z = pi.zod;
	pi.setLabel("Parhelion");
	if (!SOCKET) return;

	pi.registerTool({
		name: "ph_state",
		label: "Parhelion: state",
		description:
			"You run inside the Parhelion editor's Chat panel. Returns what the user is looking at: the focused file, cursor line and column, the selected text, open buffers (and which have unsaved edits), and the bottom and right panels (shown, size, tabs). Call this first when the user says 'this', 'here' or 'the selection'.",
		parameters: z.object({}),
		async execute() {
			return text(await ask("state"));
		},
	});

	pi.registerTool({
		name: "ph_read",
		label: "Parhelion: read buffer",
		description:
			"Read a buffer open in Parhelion, with 1-based line numbers, including edits the user has not saved. path is relative to the workspace or absolute; leave it empty for the focused file. Files that are not open: use your normal read tool.",
		parameters: z.object({
			path: z.string().optional().describe("File path; empty for the focused file"),
			from_line: z.number().int().optional().describe("First line, 1-based"),
			to_line: z.number().int().optional().describe("Last line, inclusive"),
		}),
		async execute(_id, p) {
			return text(await ask("read", [p.path, p.from_line, p.to_line]));
		},
	});

	pi.registerTool({
		name: "ph_edit",
		label: "Parhelion: edit buffer",
		description:
			"Edit a file through the Parhelion editor: replaces the single occurrence of old_text with new_text in the buffer, opening the file if needed. The user sees the change at once and can undo it with u. Prefer this to your own edit tool for files open in Parhelion, especially ones with unsaved edits. old_text must match exactly once; include surrounding lines to make it unique. Set save to write the file to disk.",
		parameters: z.object({
			path: z.string().optional().describe("File path; empty for the focused file"),
			old_text: z.string().describe("Exact text to replace; must occur exactly once"),
			new_text: z.string().describe("Replacement text"),
			save: z.boolean().optional().describe("Write the file to disk after the edit"),
		}),
		async execute(_id, p) {
			return text(await ask("edit", [p.path, p.old_text, p.new_text, p.save ? "true" : ""]));
		},
	});

	pi.registerTool({
		name: "ph_save",
		label: "Parhelion: save buffer",
		description: "Write a buffer open in Parhelion to disk. Empty path for the focused file.",
		parameters: z.object({ path: z.string().optional() }),
		async execute(_id, p) {
			return text(await ask("save", [p.path]));
		},
	});

	pi.registerTool({
		name: "ph_open",
		label: "Parhelion: open file",
		description: "Show a file in the Parhelion editor with the cursor at a 1-based line and column, to point the user at code.",
		parameters: z.object({
			path: z.string(),
			line: z.number().int().optional(),
			column: z.number().int().optional(),
		}),
		async execute(_id, p) {
			return text(await ask("open", [p.path, p.line, p.column]));
		},
	});

	pi.registerTool({
		name: "ph_panel",
		label: "Parhelion: panels",
		description:
			"Arrange Parhelion's tool panels. side 'right' is this chat panel (size in columns); side 'bottom' holds Git, Terminal and Problems (size in rows). action: show, hide, focus (give it the keyboard) or size (set size). ph_state reports current sizes and the screen size.",
		parameters: z.object({
			side: z.enum(["bottom", "right"]),
			action: z.enum(["show", "hide", "focus", "size"]),
			size: z.number().int().optional().describe("Rows (bottom) or columns (right), for action size"),
		}),
		async execute(_id, p) {
			return text(await ask("panel", [p.side, p.action, p.size]));
		},
	});

	pi.registerTool({
		name: "ph_diagnostics",
		label: "Parhelion: diagnostics",
		description:
			"Language-server errors and warnings Parhelion shows, for one open file or (empty path) every open buffer. Use after an edit to check it.",
		parameters: z.object({ path: z.string().optional() }),
		async execute(_id, p) {
			return text(await ask("diagnostics", [p.path]));
		},
	});

	// When omp's own tools change a file on disk, show the change in Parhelion.
	// Parhelion only reloads buffers without unsaved edits.
	pi.on("tool_result", async event => {
		const e = event as unknown as { toolName?: string; input?: Record<string, unknown>; isError?: boolean };
		if (e.isError || !e.toolName || e.toolName.startsWith("ph_")) return;
		if (!/write|edit|patch|replace|delete|move/i.test(e.toolName)) return;
		const path = inputPath(e.input);
		if (path) await ask("reload", [path]).catch(() => undefined);
	});
}
