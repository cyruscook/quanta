(() => {
  const node = id => document.getElementById(id);
  const activeKey = "quanta/studio/active";
  const keyFor = (id, item) => "quanta/studio/" + id + "/" + item;
  function recall(key) {
    try { return localStorage.getItem(key); } catch { return null; }
  }
  function remember(key, value) {
    try {
      if (value == null) localStorage.removeItem(key);
      else localStorage.setItem(key, value);
    } catch { /* The project on disk remains available in the picker. */ }
  }
  function encode(bytes) {
    let binary = "";
    for (let i = 0; i < bytes.length; i += 8192) binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
    return btoa(binary);
  }

  function create(bridge, backToStudio) {
    let project, review, currentFile, delivery, deliveryUrl, exportRevision;
    let busy = false, studioVisible = false, timer, pending, host = {}, viewGeneration = 0;
    let refineBase;
    const brief = node("edit-brief");
    const picker = node("project-choice");
    const dialog = node("export-dialog");
    const status = text => { node("project-progress").textContent = text; };
    const agentStatus = text => { node("agent-progress").textContent = text; node("agent-progress").hidden = !text; };

    function controls() {
      for (const id of ["use-current-photo","choose-photo","project-choice","edit-brief","check-candidates","adjust-photo","export-head","export-revision","refine-revision","delivery-download","delivery-open","export-format","export-profile","export-create","export-close"]) {
        node(id).disabled = busy;
      }
      node("develop-brief").disabled = busy || !host.canShareFeedback || !brief.value.trim();
      node("approve-revision").disabled = busy || !review || project?.head === review?.revision;
      node("project-panel").setAttribute("aria-busy", String(busy));
    }

    async function run(task, report = status, focusAfter) {
      if (busy) return;
      busy = true;
      controls();
      try { await task(); }
      catch (error) { report(error.message || "Could not complete this action. Try again."); return; }
      finally { busy = false; controls(); scheduleCheck(); }
      focusAfter?.focus();
    }

    async function library() {
      const { projects } = await bridge.project("list");
      picker.replaceChildren(new Option("Choose a project", ""), ...projects.map(p => new Option(p.name, p.id)));
      picker.value = project?.id ?? "";
      node("project-selector").hidden = !projects.length;
      return projects;
    }

    function stopChecking() {
      clearTimeout(timer);
      timer = undefined;
    }

    function setPending(value) {
      pending = value;
      if (project) remember(keyFor(project.id, "pending"), value ? JSON.stringify(value) : null);
      stopChecking();
    }

    function scheduleCheck() {
      stopChecking();
      if (!project || !pending || !studioVisible || busy || document.hidden) return;
      if (Date.now() - pending.started > 10 * 60_000) {
        agentStatus("Your brief was sent. Choose Check for reviews to look for the result.");
        return;
      }
      timer = setTimeout(() => {
        void run(async () => { await check(true); }, agentStatus);
      }, 4000);
    }

    function renderReviews() {
      const list = node("project-reviews");
      list.replaceChildren();
      for (const entry of project.reviews) {
        const button = document.createElement("button");
        button.type = "button";
        button.textContent = entry.title || "Open comparison";
        button.onclick = () => run(() => bridge.project("review", {id:project.id, review:entry.id}));
        list.append(button);
      }
    }

    async function selectProject(data) {
      const switched = project?.id !== data.id;
      project = data;
      remember(activeKey, data.id);
      if (switched) {
        refineBase = null;
        brief.value = recall(keyFor(data.id, "brief")) || "";
        try { pending = JSON.parse(recall(keyFor(data.id, "pending"))); } catch { pending = null; }
        agentStatus(pending ? "Brief sent. Waiting for a comparison…" : "");
      }
      picker.value = data.id;
      node("choose-photo").classList.remove("primary");
      node("workflow-draft").textContent = "Use in editing brief";
      node("project-heading").textContent = "Develop photograph";
      node("photo-source-label").hidden = false;
      if (switched) node("photo-source").open = false;
      node("project-help").textContent = data.width + " × " + data.height + " pixels · Original preserved";
      node("choose-photo").textContent = "Upload another photo";
      node("project-controls").hidden = false;
      renderReviews();
      controls();
      if (!currentFile?.name.toLowerCase().endsWith(".quantabrief")) {
        node("studio-title").textContent = "Saved photograph";
        node("studio-photo-name").textContent = data.name;
        const image = node("studio-photo");
        image.parentElement.dataset.file = "";
        image.hidden = true;
        const generation = ++viewGeneration;
        try {
          const preview = await bridge.project("preview", {id:data.id, revision:data.head});
          if (generation === viewGeneration && preview?.mimeType === "image/png") {
            image.src = "data:image/png;base64," + preview.data;
            image.alt = "Saved version of " + data.name;
            image.hidden = false;
          }
        } catch { /* Editing and full-resolution export remain available. */ }
      }
      scheduleCheck();
    }

    async function check(automatic) {
      if (!project) return;
      const state = await bridge.project("state", {id:project.id});
      const created = pending && state.reviews.find(r => !pending.known.includes(r.id));
      project = state;
      renderReviews();
      if (created) {
        await bridge.project("review", {id:state.id, review:created.id});
        setPending(null);
        agentStatus("");
      } else if (!automatic) {
        status(state.reviews.length ? "Project reviews are up to date." : "No comparison is ready yet.");
      }
    }

    async function upload(file) {
      if (!file) return;
      if (!file.size || file.size > 256 * 1024 * 1024) throw new Error("Choose a photograph of up to 256 MiB.");
      status("Uploading " + file.name + "…");
      const start = await bridge.project("begin", {name:file.name, size:file.size});
      try {
        for (let offset = 0; offset < file.size;) {
          const part = await file.slice(offset, offset + start.chunkSize).arrayBuffer();
          const expected = offset + part.byteLength;
          const result = await bridge.project("append", {id:start.id, offset, data:encode(new Uint8Array(part))});
          if (result.offset !== expected) throw new Error("The upload was interrupted. Choose the file again.");
          offset = expected;
          status("Uploading " + file.name + " · " + Math.round(100 * offset / file.size) + "%");
        }
        status("Developing the original preview…");
        const args = {id:start.id};
        if (/\.tiff?$/i.test(file.name) && node("source-interpretation").value) args.interpretation = node("source-interpretation").value;
        const data = await bridge.project("finish", args);
        await library();
        await selectProject(data);
        status("Photo imported. Describe the edit or adjust the photograph directly.");
      } catch (error) {
        await bridge.project("cancel", {id:start.id}).catch(() => {});
        throw error;
      }
    }

    node("use-current-photo").onclick = () => run(async () => {
      status("Importing this photograph…");
      const data = await bridge.project("import_file");
      await library();
      await selectProject(data);
      status("Photo imported. Describe the edit below.");
    }, status, brief);
    node("choose-photo").onclick = () => node("photo-upload").click();
    node("photo-upload").onchange = event => {
      const file = event.target.files[0];
      event.target.value = "";
      if (file) void run(() => upload(file), status, brief);
    };
    picker.onchange = () => {
      const id = picker.value;
      if (!id) { picker.value = project?.id || ""; return; }
      void run(async () => { status(""); await selectProject(await bridge.project("state", {id})); });
    };
    brief.oninput = () => { if (project) remember(keyFor(project.id, "brief"), brief.value); controls(); };
    node("develop-brief").onclick = () => run(async () => {
      const data = await bridge.project("state", {id:project.id});
      const notes = brief.value.trim();
      if (!notes) return;
      const prompt = [
        "Develop this photograph using the local Quanta MCP tools. Its existing document is " + JSON.stringify(data.document) + ".",
        "Photographer’s brief:\n" + notes,
        "Start from retained revision " + (refineBase || data.head) + ". Keep the original and saved head intact.",
        "Create and label an edited candidate, then call quanta_review_create with the candidate and its baseline in this document. The photographer will compare, approve and export in Quanta Studio.",
      ].join("\n\n");
      await bridge.sendBrief(prompt);
      refineBase = null;
      setPending({known:data.reviews.map(r => r.id),started:Date.now()});
      agentStatus("Brief sent. Your comparison will open here when it is ready.");
    }, agentStatus);
    node("check-candidates").onclick = () => run(() => check(false));
    node("edit-exposure").oninput = e => {
      const value = Number(e.target.value);
      node("exposure-value").textContent = (value >= 0 ? "+" : "") + value.toFixed(2) + " EV";
    };
    node("edit-saturation").oninput = e => { node("saturation-value").textContent = e.target.value + "%"; };
    node("adjust-photo").onclick = () => run(async () => {
      status("Rendering your comparison…");
      await bridge.project("adjust", { id:project.id, baseline:refineBase || project.head, exposure:Number(node("edit-exposure").value), saturation:Number(node("edit-saturation").value)/100 });
      refineBase = null; setPending(null); agentStatus("");
      status("");
    });

    const decisionStatus = text => { node("decision-status").textContent = text; };
    function renderDecision() {
      node("project-decision").hidden = !review;
      if (!review) return;
      const saved = review.revision === project.head;
      node("decision-heading").textContent = saved ? "Saved version" : "Choose this version";
      node("decision-description").textContent = review.label + (saved ? " is saved. You can export it at full resolution." : " is ready to save or export. Your original stays available.");
      controls();
    }
    node("approve-revision").onclick = () => run(async () => {
      project = await bridge.project("save", {id:project.id,revision:review.revision,expectedHead:review.expectedHead});
      review.expectedHead = project.head;
      decisionStatus("Revision saved. You can now export the full-resolution photograph.");
      renderDecision();
    }, decisionStatus);
    node("refine-revision").onclick = () => {
      if (busy || !review) return;
      const revision = review.revision;
      const notes = node("review-comment").value.trim() || node("review-recorded-comment").textContent.trim();
      void backToStudio().then(() => {
        brief.value = notes || "";
        remember(keyFor(project.id, "brief"), brief.value);
        refineBase = revision;
        status("Describe the next change to this candidate.");
        brief.focus(); controls();
      });
    };
    function clearDelivery() {
      delivery = undefined;
      if (deliveryUrl) URL.revokeObjectURL(deliveryUrl);
      deliveryUrl = undefined;
      node("delivery").hidden = true;
      node("delivery-link").hidden = true;
      node("delivery-link").removeAttribute("href");
      node("delivery-download").hidden = false;
      node("export-status").textContent = "";
    }
    for (const id of ["export-format", "export-profile"]) node(id).onchange = clearDelivery;
    dialog.addEventListener("close", clearDelivery);
    function showExport(revision, label) {
      exportRevision = revision;
      clearDelivery();
      node("export-source").textContent = project.name + " · " + label;
      dialog.showModal();
    }
    node("export-revision").onclick = () => showExport(review.revision, review.label);
    node("export-head").onclick = () => showExport(project.head, "Saved version");
    const exportStatus = text => { node("export-status").textContent = text; };
    node("export-close").onclick = () => { if (!busy) dialog.close(); };
    dialog.addEventListener("cancel", event => { if (busy) event.preventDefault(); });
    node("export-create").onclick = () => run(async () => {
      clearDelivery();
      exportStatus("Rendering the full-resolution export…");
      const format = node("export-format").value;
      delivery = await bridge.project("export", {id:project.id, revision:exportRevision, format, profile:node("export-profile").value});
      node("delivery").hidden = false;
      node("delivery-open").hidden = !host.canOpenFile;
      node("delivery-download").hidden = delivery.size > 256 * 1024 * 1024;
      node("delivery-link").hidden = true;
      node("delivery-name").textContent = delivery.filename + " · " + delivery.width + " × " + delivery.height + " pixels";
      node("delivery-path").textContent = delivery.path;
      exportStatus("Export saved on your computer.");
    }, exportStatus);
    node("delivery-open").onclick = () => run(() => bridge.openDelivery(delivery.path), exportStatus);
    node("delivery-download").onclick = () => run(async () => {
      const chunks = [];
      let offset = 0;
      while (offset < delivery.size) {
        const part = await bridge.project("download", {id:project.id, delivery:delivery.delivery, offset});
        const bytes = Uint8Array.from(atob(part.data), char => char.charCodeAt(0));
        if (!bytes.length || part.size !== delivery.size || offset + bytes.length > delivery.size) throw new Error("The export changed. Export this version again.");
        chunks.push(bytes);
        offset += bytes.length;
        exportStatus("Preparing download · " + Math.round(100 * offset / delivery.size) + "%");
      }
      if (deliveryUrl) URL.revokeObjectURL(deliveryUrl);
      const type = {jpg:"image/jpeg",png:"image/png",tif:"image/tiff"}[delivery.filename.split(".").pop()];
      deliveryUrl = URL.createObjectURL(new Blob(chunks, {type}));
      const link = node("delivery-link");
      link.href = deliveryUrl;
      link.download = delivery.filename;
      link.hidden = false;
      node("delivery-download").hidden = true;
      exportStatus("Download ready.");
      link.focus();
    }, exportStatus);
    document.addEventListener("visibilitychange", scheduleCheck);
    return {
      hasProject() { return Boolean(project); },
      useWorkflow(workflow) {
        if (!project) return;
        brief.value = workflow.name + ". " + workflow.description;
        remember(keyFor(project.id, "brief"),brief.value);
        brief.focus();
        controls();
      },
      showStudio(file) {
        studioVisible = true;
        if (file && file.resourceUri !== currentFile?.resourceUri) {
          project = undefined;
          setPending(null);
          node("project-controls").hidden = true;
          node("photo-source-label").hidden = true;
          node("photo-source").open = true;
          status("");
          agentStatus("");
        }
        currentFile = file;
        node("use-current-photo").hidden = !file || !/\.(jpe?g|png)$/i.test(file.name);
        review = null;
        renderDecision();
        node("project-panel").hidden = false;
        void run(async () => {
          const projects = await library();
          const saved = project?.id || (!file && recall(activeKey));
          if (saved && projects.some(p => p.id === saved)) await selectProject(await bridge.project("state", {id:saved}));
        });
      },
      showReview(session) {
        studioVisible = false;
        stopChecking();
        const item = session.review.items[session.index];
        const expectedHead = review?.expectedHead ?? project?.head;
        review = project && session.projectId === project.projectId ? {
          revision:item.candidate_revision, expectedHead, label:session.labels[session.index].candidate,
        } : null;
        decisionStatus("");
        renderDecision();
      },
      hostChanged(value) { host = value; controls(); },
    };
  }
  globalThis.quantaProject = Object.freeze({create});
})();
