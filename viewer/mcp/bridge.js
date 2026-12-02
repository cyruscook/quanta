(() => {
  const protocolVersion = "2026-01-26";
  const tokenKey = "quanta/reviewToken";
  const submissionKey = "quanta/reviewSubmission";
  const displayModes = ["inline", "fullscreen"];
  const initializeTimeout = 5_000;
  const requestTimeout = 60_000;
  const maxContextLength = 16_000;

  const isObject = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
  const isId = (value) => typeof value === "string" || Number.isInteger(value);

  function withoutToken(result) {
    if (!isObject(result?._meta) || !Object.hasOwn(result._meta, tokenKey)) return result;
    const { [tokenKey]: _token, ...metadata } = result._meta;
    return { ...result, _meta: metadata };
  }

  function viewerUrl(value) {
    if (typeof value !== "string") return null;
    try {
      const url = new URL(value);
      if (url.origin === "https://cyruscook.github.io" && url.pathname === "/quanta/viewer/"
        && !url.username && !url.password) return url.href;
    } catch {
      return null;
    }
    return null;
  }

  function savedFeedback(submission, session) {
    if (!isObject(submission) || submission.version !== 1 || submission.review_id !== session.reviewId
      || submission.project_id !== session.projectId || !Array.isArray(submission.comments)
      || submission.comments.length !== session.itemIds.length) return null;
    const comments = [];
    for (const [index, note] of submission.comments.entries()) {
      if (note?.item_id !== session.itemIds[index] || typeof note.comment !== "string") return null;
      if (note.comment.trim()) comments.push({ item_id: note.item_id, comment: note.comment });
    }
    return { project_id: session.projectId, review_id: session.reviewId, comments };
  }

  function contextFeedback(feedback) {
    const { comments, ...identifiers } = feedback;
    const included = [];
    let remaining = maxContextLength;
    for (const note of comments) {
      remaining -= JSON.stringify(note).length;
      if (remaining < 0) break;
      included.push(note);
    }
    return {
      ...identifiers,
      comments: included,
      ...(included.length < comments.length ? { comments_omitted: comments.length - included.length } : {}),
    };
  }

  function feedbackText(feedback) {
    const lines = [`Feedback was saved to Quanta review ${feedback.review_id}.`];
    for (const { item_id, comment } of feedback.comments) lines.push(`Item ${item_id}: ${comment}`);
    if (feedback.comments_omitted) lines.push("Use quanta_review_read to retrieve all saved feedback.");
    if (!feedback.comments.length && !feedback.comments_omitted) lines.push("No comments were entered.");
    return lines.join("\n\n");
  }

  function create({ onToolResult, onToolCancelled, onHostContext, onStatus, onResourceUpdated } = {}) {
    const host = window.parent;
    const pending = new Map();
    let nextId = 1;
    let origin;
    let capabilities = {};
    let context = {};
    let state = "connecting";
    let session;
    let modelContextSeen = false;
    let studio = false;
    let file;
    let subscription;
    let observer;
    let animationFrame;
    let previousSize;

    function shareMode() {
      if (!isObject(capabilities.message?.text)) return null;
      return isObject(capabilities.experimental?.["openai/message"]) ? "draft" : "send";
    }

    function reportStatus() {
      const mode = shareMode();
      onStatus?.({
        state,
        canShareFeedback: mode !== null,
        shareMode: mode,
        canOpenFile: isObject(capabilities.experimental?.["openai/files"]) && isObject(capabilities.serverTools),
        canReadFile: isObject(capabilities.experimental?.["openai/resource"]),
        canOpenLink: isObject(capabilities.openLinks),
        canExpand: canDisplay("fullscreen"),
      });
    }

    function post(message, targetOrigin = origin) {
      // The handshake has no private data. An opaque sandbox has no targetable origin.
      host.postMessage({ jsonrpc: "2.0", ...message }, !targetOrigin || targetOrigin === "null" ? "*" : targetOrigin);
    }

    function request(method, params, timeout = requestTimeout) {
      const id = nextId++;
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => {
          pending.delete(id);
          reject(new Error("The chat host did not respond in time."));
        }, timeout);
        pending.set(id, { timer, resolve, reject });
        try {
          post({ id, method, params });
        } catch (error) {
          clearTimeout(timer);
          pending.delete(id);
          reject(error);
        }
      });
    }

    function close(nextState) {
      if (subscription && origin && file) post({ id: nextId++, method: "resources/unsubscribe", params: { uri: file.resourceUri } });
      window.removeEventListener("message", receive);
      window.removeEventListener("resize", scheduleSize);
      observer?.disconnect();
      if (animationFrame !== undefined) window.cancelAnimationFrame(animationFrame);
      for (const { timer, reject } of pending.values()) {
        clearTimeout(timer);
        reject(new Error("The review connection closed."));
      }
      pending.clear();
      origin = undefined;
      capabilities = {};
      context = {};
      session = undefined;
      state = nextState;
      reportStatus();
    }

    function flexibleDimension(value, maximum, defaultMaximum) {
      if (!Number.isFinite(value) || value < 1) return undefined;
      const cap = Number.isFinite(maximum) && maximum > 0 ? Math.max(1, Math.floor(maximum)) : defaultMaximum;
      return Math.min(Math.ceil(value), cap, defaultMaximum);
    }

    function scheduleSize() {
      if (animationFrame !== undefined || !origin) return;
      animationFrame = window.requestAnimationFrame(() => {
        animationFrame = undefined;
        if (context.displayMode === "fullscreen") return;
        const { width, height, maxWidth, maxHeight } = context.containerDimensions ?? {};
        const dimensions = {};
        if (!Number.isFinite(width)) {
          dimensions.width = flexibleDimension(window.innerWidth, maxWidth, 1600);
        }
        if (!Number.isFinite(height)) {
          dimensions.height = flexibleDimension(document.body.getBoundingClientRect().height, maxHeight, 900);
        }
        const key = `${dimensions.width}:${dimensions.height}`;
        if ((dimensions.width || dimensions.height) && key !== previousSize) {
          previousSize = key;
          post({ method: "ui/notifications/size-changed", params: dimensions });
        }
      });
    }

    function updateContext(changes) {
      if (Object.hasOwn(changes, "openai/modelContext")) modelContextSeen = true;
      // A theme-only update invalidates colour tokens supplied for the previous appearance.
      if (changes.theme && changes.theme !== context.theme && !Object.hasOwn(changes, "styles")) {
        context = { ...context, styles: undefined };
      }
      context = { ...context, ...changes };
      onHostContext?.(context);
      scheduleSize();
    }

    function rememberSubmission(submission, activeSession, restoring = false) {
      if (activeSession !== session || activeSession.feedback) return;
      const feedback = savedFeedback(submission, activeSession);
      if (!feedback) return;
      activeSession.feedback = contextFeedback(feedback);
      if (restoring && modelContextSeen) return;
      const support = capabilities.updateModelContext;
      const params = {};
      if (isObject(support?.structuredContent)) params.structuredContent = { quanta_review_feedback: activeSession.feedback };
      if (isObject(support?.text)) {
        const block = { type: "text", text: feedbackText(activeSession.feedback) };
        if (isObject(capabilities.experimental?.["openai/modelContext"])) block._meta = { "openai/title": "Review feedback", "openai/group": { title: "Quanta" } };
        if (params.structuredContent) block.annotations = { audience: ["assistant"] };
        params.content = [block];
      }
      if (Object.keys(params).length) {
        void request("ui/update-model-context", params).catch(() => {});
      }
    }

    function receiveToolResult(result) {
      if (session || !isObject(result)) return;
      if (result.structuredContent?.studio === true && !result.isError) {
        studio = true;
        file = result.structuredContent.file;
        onToolResult?.(result);
        return;
      }
      const { review, project_id: projectId, url } = result.structuredContent ?? {};
      if (!result.isError && typeof review?.id === "string" && typeof projectId === "string"
        && Array.isArray(review.items)) {
        const token = result._meta?.[tokenKey];
        session = {
          reviewId: review.id,
          projectId,
          itemIds: review.items.map((item) => item?.id),
          token: typeof token === "string" && token.length > 0 ? token : null,
          fallback: viewerUrl(url),
          feedback: null,
        };
        rememberSubmission(result._meta?.[submissionKey], session, true);
      }
      if (!session?.token) state = "read-only";
      reportStatus();
      onToolResult?.(withoutToken(result));
    }

    function receive(event) {
      if (event.source !== host || (origin !== undefined && event.origin !== origin)) return;
      const message = event.data;
      if (!isObject(message) || message.jsonrpc !== "2.0") return;
      if (!Object.hasOwn(message, "method")) {
        const entry = pending.get(message.id);
        const hasResult = Object.hasOwn(message, "result");
        const hasError = isObject(message.error) && Number.isInteger(message.error.code) && typeof message.error.message === "string";
        if (!entry || hasResult === hasError || (hasResult && Object.hasOwn(message, "error"))) return;
        clearTimeout(entry.timer);
        pending.delete(message.id);
        if (hasError) entry.reject(new Error("The chat host rejected the request."));
        else entry.resolve({ result: message.result, origin: event.origin });
        return;
      }
      if (origin === undefined || typeof message.method !== "string") return;
      if (isId(message.id)) {
        if (message.method === "ping" || message.method === "ui/resource-teardown") {
          post({ id: message.id, result: {} });
          if (message.method === "ui/resource-teardown") close("closed");
        } else {
          post({ id: message.id, error: { code: -32601, message: "Method not found" } });
        }
        return;
      }
      if (Object.hasOwn(message, "id")) return;
      switch (message.method) {
        case "notifications/resources/updated":
          if (file && message.params?.uri === file.resourceUri) onResourceUpdated?.();
          break;
        case "ui/notifications/tool-result":
          receiveToolResult(message.params);
          break;
        case "ui/notifications/host-context-changed":
          if (isObject(message.params)) {
            updateContext(message.params);
            reportStatus();
          }
          break;
        case "ui/notifications/tool-cancelled":
          if (!session) {
            state = "read-only";
            reportStatus();
            onToolCancelled?.();
          }
          break;
      }
    }

    async function initialize() {
      if (state !== "connecting") return;
      reportStatus();
      if (host === window) {
        close("read-only");
        return;
      }
      window.addEventListener("message", receive);
      try {
        const reply = await request("ui/initialize", {
          protocolVersion,
          appInfo: { name: "Quanta Review", version: "1.0.0" },
          appCapabilities: { availableDisplayModes: displayModes },
        }, initializeTimeout);
        if (state !== "connecting") return;
        const { result, origin: hostOrigin } = reply;
        if (result?.protocolVersion !== protocolVersion || !isObject(result.hostCapabilities)
          || typeof result.hostInfo?.name !== "string" || typeof result.hostInfo.version !== "string"
          || !isObject(result.hostContext) || !hostOrigin) throw new Error("Invalid MCP Apps initialize result");
        origin = hostOrigin;
        capabilities = result.hostCapabilities;
        state = isObject(capabilities.serverTools) ? "ready" : "read-only";
        post({ method: "ui/notifications/initialized" });
        updateContext(result.hostContext);
        reportStatus();
        window.addEventListener("resize", scheduleSize);
        if (typeof ResizeObserver === "function") {
          observer = new ResizeObserver(scheduleSize);
          observer.observe(document.documentElement);
          observer.observe(document.body);
        }
      } catch {
        if (state !== "closed") close("read-only");
      }
    }

    async function callTool(name, args) {
      if (state !== "ready" || !session?.token) throw new Error("Open Quanta Viewer to continue this review.");
      const activeSession = session;
      const { result } = await request("tools/call", { name, arguments: { ...args, token: activeSession.token } });
      if (!isObject(result)) throw new Error("The chat host returned an invalid review response.");
      if (!result.isError) rememberSubmission(result.structuredContent?.submission, activeSession);
      return withoutToken(result);
    }

    function canDisplay(mode) {
      return displayModes.includes(mode) && Array.isArray(context.availableDisplayModes)
        && context.availableDisplayModes.includes(mode);
    }

    queueMicrotask(initialize);
    return {
      workflowContext(workflow) {
        if (!studio || !isObject(capabilities.experimental?.["openai/modelContext"]) || !isObject(capabilities.updateModelContext?.structuredContent)) return;
        void request("ui/update-model-context", { structuredContent: { workflow: workflow.uri, title: workflow.name } }).catch(() => {});
      },
      async project(action, args = {}) {
        if (!studio || !isObject(capabilities.serverTools)) throw new Error("Open the studio in a host with access to the local Quanta server.");
        const { result } = await request("tools/call", {name: "quanta_studio_project", arguments: { ...args, action }}, 180_000);
        if (result?.isError || !isObject(result)) throw new Error(result?.structuredContent?.error?.message || "The project operation failed.");
        if (action === "adjust" || action === "review") {
          session = undefined;
          state = "ready";
          receiveToolResult(result);
          return result.structuredContent;
        }
        if (action === "preview") return result.content?.find(item => item.type === "image");
        return result.structuredContent;
      },
      async sendBrief(text) {
        if (!studio || !shareMode()) throw new Error("This host cannot send a brief. Use the direct adjustments below.");
        const params = {role:"user", content:[{type:"text",text}]};
        if (isObject(capabilities.experimental?.["openai/message"])) params._meta = {"openai/message":{target:"active",send:true}};
        const { result } = await request("ui/message", params);
        if (!isObject(result) || result.isError) throw new Error("The host could not send the brief. Your text is still here.");
      },
      async openDelivery(path) {
        if (!studio || !isObject(capabilities.experimental?.["openai/files"])) throw new Error("Opening files is unavailable in this host.");
        await request("openai/files/open", {path});
      },
      async library() {
        if (!studio) throw new Error("Open the Quanta sidebar to browse reviews.");
        const { result } = await request("tools/call", { name: "quanta_studio", arguments: {} });
        if (!result.structuredContent?.studio) throw new Error("Could not refresh reviews.");
        session = undefined;
        state = isObject(capabilities.serverTools) ? "ready" : "read-only";
        reportStatus();
        return result.structuredContent;
      },
      async resume(project, id) {
        if (!studio || session) throw new Error("Open the review library first.");
        const { result } = await request("tools/call", { name: "quanta_review_resume", arguments: { project, id } });
        if (result.isError) throw new Error("This review is no longer available. Reopen it from the project.");
        receiveToolResult(result);
      },
      async openOriginal() {
        if (!file || !isObject(capabilities.experimental?.["openai/files"])) throw new Error("This host cannot open local files.");
        const reply = await request("tools/call", { name: "quanta_opened_file", arguments: {} });
        const path = reply.result?.structuredContent?.path;
        if (!path) throw new Error("The host did not grant access to this local file.");
        await request("openai/files/open", { path });
      },
      async saveBrief(text, briefVersion) {
        if (!file || !briefVersion || !file.name.toLowerCase().endsWith(".quantabrief")) throw new Error("This brief is read-only.");
        const { result } = await request("openai/resources/write", { uri: file.resourceUri, text, ifMatch: briefVersion });
        if (result.outcome !== "saved") throw new Error("The file changed. Your edits are still here. Copy them before reloading.");
      },
      async photo() {
        if (!studio || !file || !isObject(capabilities.experimental?.["openai/resource"])) throw new Error("Photo previews require file access from the host.");
        const uri = file.resourceUri;
        if (!subscription) {
          subscription = request("resources/subscribe", { uri }).catch(() => {});
        }
        const brief = file.name.toLowerCase().endsWith(".quantabrief");
        const { result } = await request("resources/read", { uri, _meta: { "openai/resource": { representation: brief ? "text" : "blob" } } });
        if (brief) {
          const item = result.contents?.find(item => item.uri === uri && typeof item.text === "string");
          if (!item || item.text.length > 16000) throw new Error("This brief cannot be displayed. Use a text file of up to 16,000 characters.");
          const metadata = item._meta?.["openai/resource"];
          const version = metadata?.writable === true && typeof metadata.etag === "string" ? metadata.etag : null;
          return { text: item.text, version };
        }
        const image = result.contents?.find(item => item.uri === uri && typeof item.blob === "string");
        if (!image || image.blob.length > 32 * 1024 * 1024) throw new Error("This photo is too large or unavailable for an embedded preview.");
        const type = image.blob.startsWith("/9j/") ? "image/jpeg" : image.blob.startsWith("iVBORw0KGgo") ? "image/png" : null;
        if (!type) throw new Error("Choose a JPEG or PNG photograph for preview.");
        return "data:" + type + ";base64," + image.blob;
      },
      async draftWorkflow(workflow, notes) {
        const mode = shareMode();
        if (!studio || !mode) throw new Error("This host cannot add a workflow to chat.");
        const id = workflow.uri.slice("quanta://workflows/".length);
        const text = "Use Quanta’s " + workflow.name + " workflow (" + id + ") on " + (file && !file.name.toLowerCase().endsWith(".quantabrief") ? file.name : "my photograph") + ". Show me the candidate alongside the original before saving.";
        const block = { type: "text", text: notes ? text + "\n\nPhotographer’s brief:\n" + notes : text };
        if (mode === "draft") block._meta = { "openai/title": workflow.name };
        const content = [block];
        if (file && isObject(capabilities.message?.resourceLink)) content.push({ type: "resource_link", uri: file.resourceUri, name: file.name });
        const params = { role: "user", content };
        if (mode === "draft") params._meta = { "openai/message": { target: "active", send: false } };
        const { result } = await request("ui/message", params);
        if (!isObject(result) || result.isError) throw new Error("The host could not add this workflow to chat.");
      },
      loadPreview(itemId) {
        if (!session?.itemIds.includes(itemId)) return Promise.reject(new Error("This comparison is unavailable."));
        return callTool("quanta_review_app_preview", { item_id: itemId });
      },
      submit(comments) {
        return callTool("quanta_review_app_submit", { comments });
      },
      async shareFeedback(submission) {
        const mode = shareMode();
        if (!session?.feedback || submission?.review_id !== session.reviewId || !mode) {
          throw new Error("Sharing the saved feedback is unavailable in this chat.");
        }
        const params = { role: "user", content: [{ type: "text", text: feedbackText(session.feedback) }] };
        if (mode === "draft") params._meta = { "openai/message": { target: "active", send: false } };
        const { result } = await request("ui/message", params);
        if (!isObject(result) || result.isError) throw new Error("The chat host did not accept the saved feedback.");
      },
      async openViewer(url) {
        const target = viewerUrl(url);
        if (!target || target !== session?.fallback || !isObject(capabilities.openLinks)) {
          throw new Error("Open the Quanta Viewer link directly.");
        }
        const { result } = await request("ui/open-link", { url: target });
        if (!isObject(result) || result.isError) throw new Error("The chat host did not open the Viewer link.");
      },
      async requestDisplayMode(mode) {
        if (!origin || !canDisplay(mode)) throw new Error("That display mode is unavailable in this chat.");
        const { result } = await request("ui/request-display-mode", { mode });
        if (!displayModes.includes(result?.mode)) throw new Error("The chat host did not change the display mode.");
        updateContext({ displayMode: result.mode });
        return result.mode;
      },
      stop() {
        if (state !== "closed") close("closed");
      },
    };
  }

  globalThis.quantaReviewBridge = Object.freeze({ create });
})();
