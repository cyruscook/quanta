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

  function create({ onToolResult, onToolCancelled, onHostContext, onStatus } = {}) {
    const host = window.parent;
    const pending = new Map();
    let nextId = 1;
    let origin;
    let capabilities = {};
    let context = {};
    let state = "connecting";
    let session;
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
      context = { ...context, ...changes };
      onHostContext?.(context);
      scheduleSize();
    }

    function rememberSubmission(submission, activeSession) {
      if (activeSession !== session || activeSession.feedback) return;
      const feedback = savedFeedback(submission, activeSession);
      if (!feedback) return;
      activeSession.feedback = contextFeedback(feedback);
      const support = capabilities.updateModelContext;
      const params = {};
      if (isObject(support?.structuredContent)) params.structuredContent = { quanta_review_feedback: activeSession.feedback };
      if (isObject(support?.text)) {
        const block = { type: "text", text: feedbackText(activeSession.feedback) };
        if (params.structuredContent) block.annotations = { audience: ["assistant"] };
        params.content = [block];
      }
      if (Object.keys(params).length) {
        void request("ui/update-model-context", params).catch(() => {});
      }
    }

    function receiveToolResult(result) {
      if (session || !isObject(result)) return;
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
        rememberSubmission(result._meta?.[submissionKey], session);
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
