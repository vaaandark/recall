export interface ParsedQuote {
  kind: "quote" | "annotation" | "selection" | "pasted";
  label: string;
  text: string;
  comment?: string;
  source?: string;
}

export interface ContextChip {
  kind: "file" | "image" | "skill" | "ide" | "browser" | "reply";
  label: string;
  detail?: string;
}

export interface ParsedUserPrompt {
  body: string;
  quotes: ParsedQuote[];
  chips: ContextChip[];
  isSystemNotice?: boolean;
  systemLabel?: string;
  rawFallback?: string;
}

function basename(pathLike: string): string {
  const cleaned = pathLike.trim().replace(/^file:\/\//, "");
  const parts = cleaned.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || cleaned;
}

function stripTagBlock(src: string, tagName: string): string {
  const re = new RegExp(`<${tagName}(?:\\s[^>]*)?>[\\s\\S]*?<\\/${tagName}>`, "gi");
  return src.replace(re, "");
}

function extractTagContent(src: string, tagName: string): string | null {
  const re = new RegExp(`<${tagName}(?:\\s[^>]*)?>([\\s\\S]*?)<\\/${tagName}>`, "i");
  const m = src.match(re);
  return m ? m[1].trim() : null;
}

function extractAllTagContents(src: string, tagName: string): string[] {
  const re = new RegExp(`<${tagName}(?:\\s[^>]*)?>([\\s\\S]*?)<\\/${tagName}>`, "gi");
  const out: string[] = [];
  let m: RegExpExecArray | null;
  while ((m = re.exec(src)) !== null) {
    if (m[1].trim()) out.push(m[1].trim());
  }
  return out;
}

function parseAntigravityPrompt(raw: string): ParsedUserPrompt | null {
  if (
    !raw.includes("<USER_REQUEST>") &&
    !raw.includes("<ADDITIONAL_METADATA>") &&
    !raw.includes("<USER_SETTINGS_CHANGE>") &&
    !raw.includes("<SYSTEM_MESSAGE>") &&
    !raw.includes("<CONTEXT_SUMMARY>")
  ) {
    return null;
  }

  if (raw.includes("<USER_SETTINGS_CHANGE>") && !raw.includes("<USER_REQUEST>")) {
    return {
      body: "",
      quotes: [],
      chips: [],
      isSystemNotice: true,
      systemLabel: "Settings changed",
      rawFallback: raw.trim(),
    };
  }

  if (
    (raw.includes("<SYSTEM_MESSAGE>") || raw.includes("<CONTEXT_SUMMARY>")) &&
    !raw.includes("<USER_REQUEST>")
  ) {
    return {
      body: "",
      quotes: [],
      chips: [],
      isSystemNotice: true,
      systemLabel: raw.includes("<CONTEXT_SUMMARY>")
        ? "Context summary"
        : "System notification",
      rawFallback: raw.trim(),
    };
  }

  let body = extractTagContent(raw, "USER_REQUEST") ?? raw;
  const meta = extractTagContent(raw, "ADDITIONAL_METADATA") ?? "";
  const quotes: ParsedQuote[] = [];
  const chips: ContextChip[] = [];

  if (meta) {
    // Parse uploaded images
    const imgBlock = meta.match(/The user has uploaded \d+ image\(s\):\s*([\s\S]*?)(?:\n\n|$)/i);
    if (imgBlock) {
      for (const line of imgBlock[1].split("\n")) {
        const m = line.match(/^\s*-\s+(.+)$/);
        if (m) {
          const p = m[1].trim();
          if (p && !p.startsWith("You can embed")) {
            chips.push({ kind: "image", label: basename(p), detail: p });
          }
        }
      }
    }

    // Parse @[ITEM] is a [Kind]: blocks inside ADDITIONAL_METADATA
    const mentionHeaderRe = /^@\[([^\]]+)\]\s+is\s+a\s+\[([^\]]+)\]:?\s*$/gm;
    const headers: Array<{
      item: string;
      kind: string;
      start: number;
      bodyStart: number;
    }> = [];
    let mh: RegExpExecArray | null;
    while ((mh = mentionHeaderRe.exec(meta)) !== null) {
      headers.push({
        item: mh[1].trim(),
        kind: mh[2].trim(),
        start: mh.index,
        bodyStart: mh.index + mh[0].length,
      });
    }

    for (let i = 0; i < headers.length; i++) {
      const cur = headers[i];
      const end = i + 1 < headers.length ? headers[i + 1].start : meta.length;
      const sectionBody = meta.slice(cur.bodyStart, end).trim();
      const kindLower = cur.kind.toLowerCase();

      if (cur.item.toLowerCase() === "quote" || kindLower.includes("text block") || kindLower.includes("quote")) {
        if (sectionBody) {
          quotes.push({
            kind: "quote",
            label: "Quote",
            text: sectionBody,
          });
        }
      } else if (kindLower.includes("file") || kindLower.includes("directory") || kindLower.includes("artifact")) {
        chips.push({
          kind: "file",
          label: basename(cur.item),
          detail: cur.item,
        });
      } else if (kindLower.includes("code") || kindLower.includes("selection")) {
        quotes.push({
          kind: "selection",
          label: cur.kind,
          text: sectionBody || cur.item,
          source: cur.item,
        });
      } else {
        chips.push({
          kind: "ide",
          label: basename(cur.item),
          detail: `${cur.kind}: ${cur.item}`,
        });
      }
    }
  }

  // Clean leading @[Quote] token from body once captured as a quote card
  if (quotes.length > 0) {
    body = body.replace(/^@\[Quote\]\s*/i, "").trim();
  }
  // Replace verbose @[/long/path/file.ext] mentions in body with concise `@file.ext`
  body = body.replace(/@\[(\/[^\]]+)\]/g, (_, fullPath: string) => {
    const base = basename(fullPath);
    if (!chips.some((c) => c.detail === fullPath)) {
      chips.push({ kind: "file", label: base, detail: fullPath });
    }
    return `\`@${base}\``;
  });

  return { body: body.trim(), quotes, chips };
}

function parseCodexPrompt(raw: string): ParsedUserPrompt | null {
  const hasCodexMarkers =
    raw.includes("<response-annotations>") ||
    raw.includes("# Response annotations:") ||
    raw.includes("# Context from my IDE setup:") ||
    raw.includes("# Files mentioned by the user:") ||
    raw.includes("# Files pasted by the user:") ||
    raw.includes("## My request:") ||
    raw.includes("## My request for Codex:") ||
    raw.includes("<send_user_message_question_reply>") ||
    raw.includes("<external_codex_apps_open_page>") ||
    raw.includes("<in-app-browser-context>") ||
    raw.includes("<external_browser_tabs>") ||
    raw.includes("<heartbeat>") ||
    raw.includes("<codex_internal_context>") ||
    raw.includes("<image>");

  if (!hasCodexMarkers) return null;

  const quotes: ParsedQuote[] = [];
  const chips: ContextChip[] = [];
  let text = raw;

  if (text.includes("<heartbeat>")) {
    const instr = extractTagContent(text, "instructions");
    return {
      body: instr || "",
      quotes: [],
      chips: [],
      isSystemNotice: true,
      systemLabel: "Scheduled automation",
      rawFallback: raw.trim(),
    };
  }

  // 1. Codex inline response annotations (sidebar / quote review comments)
  const annRaw = extractTagContent(text, "response-annotations");
  if (annRaw) {
    try {
      const parsed = JSON.parse(annRaw);
      const list = Array.isArray(parsed) ? parsed : [parsed];
      for (const item of list) {
        if (!item || typeof item !== "object") continue;
        const quoted = String(item.text ?? item.quote ?? "").trim();
        const comment = String(item.annotation ?? item.comment ?? "").trim();
        const source = item.source ? String(item.source).trim() : undefined;
        if (quoted || comment) {
          quotes.push({
            kind: "annotation",
            label: "Annotation",
            text: quoted,
            comment: comment || undefined,
            source,
          });
        }
      }
    } catch {
      quotes.push({
        kind: "annotation",
        label: "Annotations",
        text: annRaw,
      });
    }
    text = text.replace(/# Response annotations:[\s\S]*?<\/response-annotations>/i, "");
  }

  // 2. Interactive question replies
  const replyRaw = extractTagContent(text, "send_user_message_question_reply");
  if (replyRaw) {
    let summary = "";
    try {
      const arr = JSON.parse(replyRaw);
      if (Array.isArray(arr)) {
        const parts: string[] = [];
        for (const item of arr) {
          if (item && typeof item === "object") {
            const ans = item.answer ?? item.selectedOptions ?? item.value ?? item.response;
            if (Array.isArray(ans)) {
              parts.push(ans.map(String).join(", "));
            } else if (ans != null) {
              parts.push(String(ans));
            }
          }
        }
        summary = parts.filter(Boolean).join(" · ");
      }
    } catch {
      summary = replyRaw;
    }
    chips.push({
      kind: "reply",
      label: "Question reply",
      detail: summary || replyRaw,
    });
    text = stripTagBlock(text, "send_user_message_question_reply");
    if (!text.trim() && summary) {
      return { body: summary, quotes, chips };
    }
  }

  // 3. Codex App / Browser sidebar context tags
  for (const bTag of ["external_codex_apps_open_page", "in-app-browser-context", "external_browser_tabs"]) {
    const val = extractTagContent(text, bTag);
    if (val) {
      const isEmptyPage = val === '{"page_id":null}' || val === "{}";
      if (!isEmptyPage) {
        let label = "Browser context";
        try {
          const obj = JSON.parse(val);
          const title = obj.title || obj.url || obj.page_id;
          if (title) label = String(title).slice(0, 48);
        } catch {
          const firstLine = val.split("\n").find((l) => l.trim());
          if (firstLine) label = firstLine.trim().slice(0, 48);
        }
        chips.push({ kind: "browser", label, detail: val });
      }
      text = stripTagBlock(text, bTag);
    }
  }

  text = stripTagBlock(text, "codex_internal_context");
  text = stripTagBlock(text, "environment_context");

  // Handle <image> placeholders
  if (/<image(?:\s[^>]*)?>/i.test(text)) {
    const imgCount = (text.match(/<image(?:\s[^>]*)?>/gi) || []).length;
    chips.push({
      kind: "image",
      label: imgCount > 1 ? `${imgCount} images` : "Image",
    });
    text = text.replace(/<image(?:\s[^>]*)?>[\s\S]*?<\/image>/gi, "");
    text = text.replace(/<image(?:\s[^>]*)?\s*\/?>/gi, "");
  }

  // 4. IDE Sidebar & Pasted / Mentioned files sections
  const myReqRe = /^##\s+My request(?: for Codex)?:\s*$/im;
  const reqMatch = myReqRe.exec(text);
  if (reqMatch) {
    const beforeReq = text.slice(0, reqMatch.index);
    const afterReq = text.slice(reqMatch.index + reqMatch[0].length).trim();

    // Active file
    const activeFileMatch = beforeReq.match(/##\s+Active file:\s*([^\n]+)/i);
    if (activeFileMatch) {
      const fp = activeFileMatch[1].trim();
      chips.push({ kind: "ide", label: `Active: ${basename(fp)}`, detail: fp });
    }

    // Selected code in IDE sidebar
    const selectedCodeMatch = beforeReq.match(
      /##\s+(?:Selected (?:code|text)|Selection)[^\n]*:\s*\n([\s\S]*?)(?=\n##\s|$)/i
    );
    if (selectedCodeMatch && selectedCodeMatch[1].trim()) {
      quotes.push({
        kind: "selection",
        label: "IDE Selection",
        text: selectedCodeMatch[1].trim(),
      });
    }

    // Mentioned files
    const mentionedMatch = beforeReq.match(
      /#\s+Files mentioned by the user:\s*\n([\s\S]*?)(?=\n#\s|$)/i
    );
    if (mentionedMatch) {
      const fileHeaders = mentionedMatch[1].match(/^##\s+(.+)$/gm) || [];
      for (const fh of fileHeaders) {
        const name = fh.replace(/^##\s+/, "").trim();
        chips.push({ kind: "file", label: basename(name), detail: name });
      }
    }

    // Pasted files / snippets
    const pastedMatch = beforeReq.match(
      /#\s+Files pasted by the user:\s*\n([\s\S]*?)(?=\n#\s|$)/i
    );
    if (pastedMatch) {
      const sections = pastedMatch[1].split(/^##\s+/m).filter((s) => s.trim());
      for (const sec of sections) {
        const nl = sec.indexOf("\n");
        const heading = (nl >= 0 ? sec.slice(0, nl) : sec).trim().replace(/^"|"$/g, "");
        const content = nl >= 0 ? sec.slice(nl + 1).trim() : "";
        quotes.push({
          kind: "pasted",
          label: "Pasted",
          source: heading.slice(0, 64),
          text: content || heading,
        });
      }
    }

    // Open tabs count
    const tabsMatch = beforeReq.match(/##\s+Open tabs:\s*\n([\s\S]*?)(?=\n##\s|$)/i);
    if (tabsMatch) {
      const tabLines = tabsMatch[1]
        .split("\n")
        .map((l) => l.trim())
        .filter((l) => l.startsWith("- "));
      if (tabLines.length > 0) {
        chips.push({
          kind: "ide",
          label: `${tabLines.length} open tabs`,
          detail: tabLines.map((l) => l.slice(2)).join("\n"),
        });
      }
    }

    text = afterReq;
  }

  const finalBody = text.trim();
  if (!finalBody && quotes.length === 0 && chips.length === 0) {
    return {
      body: "",
      quotes: [],
      chips: [],
      isSystemNotice: true,
      systemLabel: "IDE context metadata",
      rawFallback: raw.trim(),
    };
  }

  return { body: finalBody, quotes, chips };
}

function parseCursorPrompt(raw: string): ParsedUserPrompt | null {
  const hasCursorTags =
    raw.includes("<user_query>") ||
    raw.includes("<timestamp>") ||
    raw.includes("<manually_attached_skills>") ||
    raw.includes("<image_files>") ||
    raw.includes("<attached_files>") ||
    raw.includes("<code_selection>") ||
    raw.includes("<available_subagent_types>") ||
    raw.includes("<dynamic_tool_catalog>") ||
    raw.includes("<mcp_server_catalog>") ||
    raw.includes("<open_subagent_context>");

  if (!hasCursorTags) return null;

  const quotes: ParsedQuote[] = [];
  const chips: ContextChip[] = [];

  // Extract attached skills
  for (const skBlock of extractAllTagContents(raw, "manually_attached_skills")) {
    const skillNames = skBlock.match(/Skill Name:\s*([^\n]+)/gi) || [];
    if (skillNames.length > 0) {
      for (const sn of skillNames) {
        const name = sn.replace(/Skill Name:\s*/i, "").trim();
        chips.push({ kind: "skill", label: name });
      }
    } else {
      chips.push({ kind: "skill", label: "Attached skill", detail: skBlock.slice(0, 120) });
    }
  }

  // Extract image files
  for (const imgBlock of extractAllTagContents(raw, "image_files")) {
    const paths = imgBlock
      .split("\n")
      .map((l) => l.trim())
      .filter((l) => l.startsWith("/") || /\.(png|jpe?g|webp|gif)$/i.test(l));
    if (paths.length > 0) {
      for (const p of paths) {
        chips.push({ kind: "image", label: basename(p), detail: p });
      }
    } else {
      chips.push({ kind: "image", label: "Attached image" });
    }
  }

  // Extract code selections
  for (const sel of extractAllTagContents(raw, "code_selection")) {
    quotes.push({
      kind: "selection",
      label: "Code Selection",
      text: sel,
    });
  }

  // Extract attached files
  for (const af of extractAllTagContents(raw, "attached_files")) {
    const pathMatches = af.match(/<file_path>([^<]+)<\/file_path>/gi) || [];
    if (pathMatches.length > 0) {
      for (const pm of pathMatches) {
        const fp = pm.replace(/<\/?file_path>/gi, "").trim();
        chips.push({ kind: "file", label: basename(fp), detail: fp });
      }
    } else {
      for (const line of af.split("\n")) {
        const m = line.match(/(?:path|file)\s*[:=]\s*([^\s<>"]+)/i);
        if (m) {
          chips.push({ kind: "file", label: basename(m[1]), detail: m[1] });
        }
      }
    }
  }

  // Prefer explicit <user_query> content if present
  const userQuery = extractTagContent(raw, "user_query");
  let body = userQuery ?? raw;

  if (!userQuery) {
    for (const noiseTag of [
      "timestamp",
      "manually_attached_skills",
      "image_files",
      "attached_files",
      "code_selection",
      "available_subagent_types",
      "available_subagent_models",
      "dynamic_tool_catalog",
      "dynamic_tool_namespaces",
      "dynamic_tools",
      "mcp_server_catalog",
      "mcp_meta_tools",
      "mcp_meta_tool_servers",
      "open_subagent_context",
    ]) {
      body = stripTagBlock(body, noiseTag);
    }
  }

  body = body.trim();
  if (!body && quotes.length === 0 && chips.length === 0) {
    return {
      body: "",
      quotes: [],
      chips: [],
      isSystemNotice: true,
      systemLabel: "Agent context injection",
      rawFallback: raw.trim(),
    };
  }

  return { body, quotes, chips };
}

export function parseUserPrompt(rawText: string, providerId?: string): ParsedUserPrompt {
  const raw = rawText.trim();
  if (!raw) {
    return { body: "", quotes: [], chips: [] };
  }

  // Try provider-specific parsers first, then fall back across all parsers
  // (helps when inspecting mixed or external providers using standard wrappers)
  const parsers =
    providerId === "antigravity"
      ? [parseAntigravityPrompt, parseCodexPrompt, parseCursorPrompt]
      : providerId === "codex"
        ? [parseCodexPrompt, parseAntigravityPrompt, parseCursorPrompt]
        : providerId === "cursor"
          ? [parseCursorPrompt, parseCodexPrompt, parseAntigravityPrompt]
          : [parseAntigravityPrompt, parseCodexPrompt, parseCursorPrompt];

  for (const parse of parsers) {
    const res = parse(raw);
    if (res) return res;
  }

  // Generic enhancement: extract leading @file mentions as subtle chips if present
  const chips: ContextChip[] = [];
  const fileMentions = raw.match(/(?:^|\s)@([A-Za-z0-9_./-]+\.[A-Za-z0-9]{1,8})\b/g) || [];
  for (const fm of fileMentions) {
    const fp = fm.trim().slice(1);
    if (!chips.some((c) => c.detail === fp)) {
      chips.push({ kind: "file", label: basename(fp), detail: fp });
    }
  }

  return { body: raw, quotes: [], chips };
}
