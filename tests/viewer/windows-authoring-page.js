/* Shared browser-side qualification steps for Playwright and Safari WebDriver. */
(() => {
  const element = id => document.getElementById(id);
  const preview = '#photo canvas[data-revision]';
  const check = (condition, message) => {
    if (!condition) throw new Error(message);
  };

  async function until(condition, description) {
    const deadline = performance.now() + 30_000;
    while (performance.now() < deadline) {
      const result = await condition();
      if (result) return result;
      await new Promise(resolve => setTimeout(resolve, 50));
    }
    const status = [element('preview-status')?.textContent, element('selection-status')?.textContent,
      element('notice-message')?.textContent].filter(Boolean).join(' | ');
    throw new Error(`Timed out waiting for ${description}. ${status}`);
  }

  function client() {
    const port = window.quanta.connect();
    let next = 0;
    return {
      call(command, request) {
        return new Promise((resolve, reject) => {
          const id = ++next;
          let progress = false;
          const timer = setTimeout(() => reject(new Error(`${command} timed out`)), 30_000);
          port.onmessage = ({ data }) => {
            if (data.id !== id) return;
            if (data.type === 'progress') {
              progress = true;
              return;
            }
            clearTimeout(timer);
            if (!progress) reject(new Error(`${command} did not report progress`));
            else resolve(data);
          };
          port.postMessage({ version: 3, id, command, request });
        });
      },
      close() {
        port.postMessage({ type: 'close', id: ++next });
        port.close();
      },
    };
  }

  async function success(agent, command, request) {
    const reply = await agent.call(command, request);
    check(reply.type === 'result', `${command}: ${JSON.stringify(reply.error)}`);
    return reply;
  }

  async function fileDigest(bytes) {
    const hash = await crypto.subtle.digest('SHA-256', bytes);
    return [...new Uint8Array(hash)].map(byte => byte.toString(16).padStart(2, '0')).join('');
  }

  function selectPoint(x, y) {
    const canvas = element('selection-canvas');
    const box = canvas.getBoundingClientRect();
    check(box.width > 0 && box.height > 0, 'The selection canvas is not visible');
    canvas.dispatchEvent(new MouseEvent('click', {
      clientX: box.left + x * box.width / 32,
      clientY: box.top + y * box.height / 48,
      bubbles: true,
    }));
  }

  async function measureSelection() {
    check(!element('selection-preview').disabled, 'The selection preview control is disabled');
    const started = performance.now();
    element('selection-preview').click();
    await until(() => element('selection-status').textContent.includes('Mask ready')
      && !element('selection-apply').disabled, 'a rendered selection mask');
    return performance.now() - started;
  }

  async function authoredProject() {
    return until(() => window.quanta.project(), 'the active authoring project');
  }

  async function renderFixture(sourceBase64, expectedBuild) {
    const build = await fetch('../version.json').then(response => response.json());
    check(!expectedBuild || build.commit === expectedBuild, `Expected build ${expectedBuild}, got ${build.commit}`);
    check(typeof build.version === 'string' && build.version.length > 0, 'Missing viewer version');
    check(!crossOriginIsolated, 'Expected the single-thread deployment configuration');
    await until(() => typeof window.quanta?.connect === 'function' &&
      !element('welcome-new').hidden && element('version-welcome').textContent.trim(),
    'the browser authoring controls');

    const source = Uint8Array.from(atob(sourceBase64), char => char.charCodeAt(0));
    const input = element('new-project-input');
    const file = new File([source], 'portrait-6.jpg', { type: 'image/jpeg' });
    Object.defineProperty(input, 'files', { configurable: true, value: [file] });
    const opened = performance.now();
    try {
      input.dispatchEvent(new Event('change', { bubbles: true }));
    } finally {
      delete input.files;
    }
    await until(() => element('project-mode').textContent === 'Browser project'
      && document.querySelector(preview), 'the rendered browser project');
    const openMs = performance.now() - opened;
    const doc = await authoredProject();
    const agent = client();
    try {
      const { result: before } = await success(agent, 'describe', { document: doc });
      const baseline = before.head;
      const sourceDigest = await fileDigest(source);
      check(before.source.identity.digest === sourceDigest, 'The project source digest differs from the fixture');
      check(before.source.identity.interpretation.orientation === 6, 'The fixture lost EXIF orientation');
      check(before.models.some(model => model.id === 'cpu-point-v2'), 'Point-guided selection is unavailable');

      const frameStart = performance.now();
      element('show-selection').click();
      const canvas = await until(() => {
        const frame = element('selection-canvas');
        return element('selection-dialog').open && !frame.hidden && frame.width && frame.height && frame;
      }, 'the oriented selection canvas');
      const selectionFrame = { width: canvas.width, height: canvas.height };
      check(Math.abs(canvas.width - canvas.height * 32 / 48) <= 1, 'The selection canvas lost its orientation');
      const frameMs = performance.now() - frameStart;
      selectPoint(8, 8);
      const firstSelectionMs = await measureSelection();
      element('selection-mode').value = 'exclude';
      selectPoint(24, 8);
      const correctedSelectionMs = await measureSelection();

      const applyStart = performance.now();
      element('selection-apply').click();
      await until(() => !element('selection-dialog').open
        && document.querySelector('#comparison-photo-b canvas[data-revision]'),
      'a side-by-side candidate comparison');
      const applyMs = performance.now() - applyStart;
      const candidate = document.querySelector('#comparison-photo-b canvas[data-revision]').dataset.revision;
      check(candidate !== baseline, 'The comparison did not select the candidate');
      const { result: proposed } = await success(agent, 'describe', { document: doc, revision: candidate });
      check(proposed.head === baseline, 'Applying the selection advanced the saved head');
      const edit = proposed.revision.recipe.operations.find(operation => operation.type === 'exposure');
      check(edit?.mask && proposed.masks[edit.mask]?.kind?.type === 'raster', 'The candidate omitted materialized coverage');

      const saved = performance.now();
      check(!element('save-project').disabled && !element('save-project').hidden, 'The save control is unavailable');
      element('save-project').click();
      await until(() => element('save-project').hidden || element('save-project').disabled
        || element('notice-message').textContent.includes('saved'), 'the application to finish saving');
      const { result: head } = await success(agent, 'describe', { document: doc });
      const saveMs = performance.now() - saved;
      check(head.head === candidate, 'The save control did not advance the head');
      const stale = await agent.call('save', { document: doc, revision: baseline, expected_head: baseline });
      check(stale.type === 'error' && stale.error.code === 'head_conflict', 'A stale expected head did not conflict');

      const exportStart = performance.now();
      const output = await success(agent, 'export', {
        document: doc, revision: candidate, destination: 'developed.png', format: 'png',
      });
      const image = await output.files.image.arrayBuffer();
      const exportMs = performance.now() - exportStart;
      const header = new DataView(image);
      check(header.getUint32(0) === 0x89504e47 && header.getUint32(16) === 32 && header.getUint32(20) === 48,
        'The exported PNG is not 32 × 48');
      check(await fileDigest(image) === output.result.digest, 'The encoded PNG does not match its receipt');
      const backupStart = performance.now();
      const archive = await success(agent, 'backup', { document: doc, destination: 'portrait-6.quanta' });
      const zip = await archive.files.project.arrayBuffer();
      const backupMs = performance.now() - backupStart;
      check(new DataView(zip).getUint32(0) === 0x504b0304 && archive.result.head === candidate,
        'The portable project archive does not match its receipt');
      await until(() => navigator.serviceWorker.controller, 'the installed offline application');
      return {
        build, userAgent: navigator.userAgent, hardwareConcurrency: navigator.hardwareConcurrency,
        crossOriginIsolated, referenceThreads: 1, sourceBytes: source.byteLength, sourceDigest,
        width: 32, height: 48, selectionFrame, document: doc, baseline, candidate, mask: edit.mask,
        imageDigest: output.result.digest, imageBytes: image.byteLength, archiveBytes: zip.byteLength,
        timingsMs: { openMs, frameMs, firstSelectionMs, correctedSelectionMs, applyMs, saveMs, exportMs, backupMs },
      };
    } finally {
      agent.close();
    }
  }

  async function findModelPack(id) {
    return (await window.quanta.models.status()).find(model => model.id === id);
  }

  function packIsUninstalled(pack) {
    return pack?.status === (pack?.download_url ? 'downloadable' : 'missing');
  }

  async function renderGrade(pack, authored) {
    const fromBase64 = value => Uint8Array.from(atob(value), char => char.charCodeAt(0));
    const manifestBytes = fromBase64(pack.manifest);
    const graphBytes = fromBase64(pack.graph);
    const manifest = JSON.parse(new TextDecoder().decode(manifestBytes));
    const graph = manifest.assets.find(asset => asset.name === 'grade.onnx');
    check(graphBytes.length === graph.bytes && await fileDigest(graphBytes) === graph.sha256,
      'The test did not supply the reviewed grade graph');
    const manifestDigest = await fileDigest(manifestBytes);
    check(packIsUninstalled(await findModelPack(manifest.id)), 'Expected the model pack to be available for installation');

    const files = [
      new File([manifestBytes], 'manifest.json', { type: 'application/json' }),
      new File([graphBytes], graph.name, { type: 'application/octet-stream' }),
    ];
    const input = element('model-input');
    Object.defineProperty(input, 'files', { configurable: true, value: files });
    const installStart = performance.now();
    try {
      input.dispatchEvent(new Event('change', { bubbles: true }));
    } finally {
      delete input.files;
    }
    await until(async () => (await findModelPack(manifest.id))?.status === 'installed' && !element('show-grade').hidden,
      'offline installation of the reviewed grade pack');
    const installMs = performance.now() - installStart;

    const { document: doc, candidate: prior } = authored;
    const agent = client();
    try {
      element('show-grade').click();
      await until(() => element('grade-dialog').open, 'the adaptive grade dialog');
      element('grade-strength').value = '0.85';
      const started = performance.now();
      element('grade-submit').click();
      const candidate = await until(() => {
        const compared = document.querySelector('#comparison-photo-b canvas[data-revision]')?.dataset.revision;
        return !element('grade-dialog').open && compared !== prior && compared;
      }, 'a new adaptive grade candidate');
      const inferenceAndReviewMs = performance.now() - started;
      const { result: grade } = await success(agent, 'describe', { document: doc, revision: candidate });
      const node = grade.revision.recipe.operations.find(operation => operation.type === 'adaptive_grade');
      const receipt = Object.values(grade.inferences).find(({ metadata }) => metadata.candidate === candidate)?.metadata;
      check(grade.head === prior && node?.params.strength === 0.85 && node.params.lut === receipt?.lut_sha256,
        'The review did not present an editable, retained grade');
      check(receipt.pack_manifest_sha256 === manifestDigest && receipt.graph_sha256 === graph.sha256
        && receipt.runtime === 'onnxruntime-web-wasm-1.23.2',
        'The grade receipt does not identify the reviewed CPU graph and runtime');

      element('save-project').click();
      await until(() => element('save-project').disabled, 'the grade to be saved');
      const { result: committed } = await success(agent, 'describe', { document: doc });
      check(committed.head === candidate, 'The accepted grade did not become the saved head');
      const output = await success(agent, 'export', {
        document: doc, revision: candidate, destination: 'graded.png', format: 'png',
      });
      const imageDigest = await fileDigest(await output.files.image.arrayBuffer());
      check(imageDigest === output.result.digest && imageDigest !== authored.imageDigest,
        'The applied LUT did not change the delivered image');

      return { candidate, imageDigest, pack: manifest.id, revision: manifest.revision, manifestDigest,
        graphSha256: graph.sha256, graphBytes: graphBytes.length, lutSha256: receipt.lut_sha256,
        runtime: receipt.runtime, strength: node.params.strength, timingsMs: { installMs, inferenceAndReviewMs } };
    } finally {
      agent.close();
    }
  }

  function deleteModelCache() {
    return new Promise((finish, reject) => {
      const deletion = indexedDB.deleteDatabase('quanta-models');
      deletion.onsuccess = finish;
      deletion.onerror = () => reject(deletion.error);
      deletion.onblocked = () => reject(new Error('The grade pack cache could not be deleted'));
    });
  }

  async function replayFixture(expected) {
    const accepted = expected.grade ?? expected;
    await until(() => element('project-mode')?.textContent === 'Browser project'
      && document.querySelector(`${preview}[data-revision="${accepted.candidate}"]`),
    'the saved revision after reloading');
    const doc = await authoredProject();
    check(doc === expected.document, 'The reloaded project identity changed');
    const agent = client();
    try {
      if (expected.grade) {
        const before = await findModelPack(expected.grade.pack);
        check(packIsUninstalled(before), 'The grade pack survived its removal or left the registry');
        const missing = await agent.call('grade', { document: doc, revision: expected.candidate, id: 'model_deleted' });
        check(missing.type === 'error' && missing.error.code === 'model_unavailable', 'A new grade ran without weights');
      }
      const replay = await success(agent, 'export', {
        document: doc, revision: accepted.candidate, destination: 'replayed.png', format: 'png',
      });
      check(replay.result.digest === accepted.imageDigest, 'Reopened pixels differ from the saved export');
    } finally {
      agent.close();
    }
  }

  globalThis.hostedAuthoring = { renderFixture, renderGrade, deleteModelCache, replayFixture };
})();
