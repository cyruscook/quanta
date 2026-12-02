"use strict";

const loaded = {};
let verifiedAssets;
let rejectedCorruption = false;

async function bytes(name) {
    const response = await fetch("/pack/" + name);
    if (!response.ok) throw new Error(`Failed to load pinned probe asset ${name}`);
    return response.arrayBuffer();
}

async function matchesAsset(data, asset) {
    if (data.byteLength !== asset.bytes) return false;
    const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", data));
    const hex = Array.from(digest, byte => byte.toString(16).padStart(2, "0")).join("");
    return hex === asset.sha256;
}

async function modelBytes(name) {
    const data = await bytes(name);
    const asset = verifiedAssets[name];
    if (!asset || !(await matchesAsset(data, asset))) throw new Error(`Model digest failed: ${name}`);
    if (!rejectedCorruption) {
        const changed = new Uint8Array(data.slice(0));
        changed[changed.length - 1] ^= 1;
        rejectedCorruption = !(await matchesAsset(changed, asset));
        if (!rejectedCorruption) throw new Error("Corrupt model bytes passed verification");
    }
    return data;
}

async function floats(name) {
    return new Float32Array(await bytes(name));
}

async function loadOrt(name, cases, height, width, label = name) {
    const graph = await modelBytes(name + ".onnx");
    const then = performance.now();
    const session = await ort.InferenceSession.create(graph, {executionProviders: ["wasm"]});
    const coldMs = performance.now() - then;
    const data = await Promise.all(cases.map(async index => ({
        input: await floats(`${name}-${index}.input`),
        expected: await floats(`${name}-${index}.native`),
    })));
    loaded[label] = {session, data, shape: [1, 3, height, width]};
    return {coldMs, graphBytes: graph.byteLength};
}

window.loadModels = async (feature, assets) => {
    verifiedAssets = assets;
    const load = {};
    ort.env.wasm.numThreads = 1;
    ort.env.wasm.proxy = false;
    ort.env.wasm.wasmPaths = "/ort/";
    if (feature === "all" || feature === "grade") load.grade = await loadOrt("grade", [0, 1], 256, 256);
    if (feature === "all" || feature === "depth") load.depth = await loadOrt("depth", [0], 256, 256);
    if (feature === "depth-anything") load["depth-anything"] = await loadOrt("depth-anything", [0], 504, 518);
    if (feature === "all" || feature === "style") {
        await tf.setBackend("cpu");
        tflite.setWasmPath("/tf-wasm/");
        const [predictBytes, transferBytes] = await Promise.all([modelBytes("prediction.tflite"), modelBytes("transfer.tflite")]);
        const then = performance.now();
        const predictor = await tflite.loadTFLiteModel(predictBytes, {numThreads: 1});
        const transfer = await tflite.loadTFLiteModel(transferBytes, {numThreads: 1});
        load.style = {coldMs: performance.now() - then, graphBytes: predictBytes.byteLength + transferBytes.byteLength};
        const content = await floats("style-content.input");
        const styles = await Promise.all([0, 1].map(async index => ({
            input: await floats(`style-${index}.input`),
            expected: await floats(`style-${index}.native`),
        })));
        loaded.style = {predictor, transfer, content, styles};
    }
    if (feature === "style-onnx") {
        const [prediction, transformation] = await Promise.all([
            modelBytes("style-prediction.onnx"), modelBytes("style-transfer.onnx"),
        ]);
        const then = performance.now();
        const predictor = await ort.InferenceSession.create(prediction, {executionProviders: ["wasm"]});
        const transfer = await ort.InferenceSession.create(transformation, {executionProviders: ["wasm"]});
        load.styleOnnx = {coldMs: performance.now() - then, graphBytes: prediction.byteLength + transformation.byteLength};
        const content = await floats("style-content.input");
        const styles = await Promise.all([0, 1].map(async index => ({
            input: await floats(`style-${index}.input`),
            expected: await floats(`style-${index}.onnx-native`),
        })));
        loaded.styleOnnx = {predictor, transfer, content, styles};
    }
    return {...load, rejectedCorruption};
};

function compare(actual, expected) {
    if (actual.length !== expected.length) throw new Error("Graph output shape changed");
    let sum = 0;
    let max = 0;
    let minExpected = Infinity;
    let maxExpected = -Infinity;
    for (let i = 0; i < actual.length; i++) {
        const error = Math.abs(actual[i] - expected[i]);
        if (!Number.isFinite(error)) throw new Error("Non-finite graph difference");
        sum += error;
        max = Math.max(max, error);
        minExpected = Math.min(minExpected, expected[i]);
        maxExpected = Math.max(maxExpected, expected[i]);
    }
    return {max, mean: sum / actual.length, expectedRange: maxExpected - minExpected};
}

async function runOrt(model) {
    const {session, data, shape} = model;
    const rows = [];
    for (const {input, expected} of data) {
        const inputTensor = new ort.Tensor("float32", input, shape);
        const then = performance.now();
        const output = await session.run({[session.inputNames[0]]: inputTensor});
        rows.push({ms: performance.now() - then, ...compare(output[session.outputNames[0]].data, expected)});
    }
    await session.release();
    return rows;
}

window.runModels = async thresholds => {
    const results = {};
    if (loaded.grade) {
        const rows = await runOrt(loaded.grade);
        results.grade = {rows, pass: rows.every(row => row.max <= thresholds.adaptive_lut.native_wasm_lut_max_absolute_error)};
    }
    for (const model of ["depth", "depth-anything"]) {
        if (!loaded[model]) continue;
        const rows = await runOrt(loaded[model]);
        results[model] = {rows, pass: rows.every(row => row.max / row.expectedRange <= thresholds.depth.native_wasm_error_relative_to_native_range)};
    }
    if (loaded.style) {
        const {predictor, transfer, content, styles} = loaded.style;
        const rows = [];
        const contentTensor = tf.tensor(content, [1, 384, 384, 3]);
        for (const {input, expected} of styles) {
            const styleTensor = tf.tensor(input, [1, 256, 256, 3]);
            const then = performance.now();
            const embedding = predictor.predict(styleTensor);
            const styled = transfer.predict([contentTensor, embedding]);
            rows.push({ms: performance.now() - then, ...compare(styled.dataSync(), expected)});
            tf.dispose([styleTensor, embedding, styled]);
        }
        contentTensor.dispose();
        results.style = {rows, pass: rows.every(row =>
            row.max <= thresholds.style.native_wasm_rgb_max_absolute_error &&
            row.mean <= thresholds.style.native_wasm_rgb_mean_absolute_error)};
    }
    if (loaded.styleOnnx) {
        const {predictor, transfer, content, styles} = loaded.styleOnnx;
        const rows = [];
        const contentTensor = new ort.Tensor("float32", content, [1, 384, 384, 3]);
        for (const {input, expected} of styles) {
            const styleTensor = new ort.Tensor("float32", input, [1, 256, 256, 3]);
            const then = performance.now();
            const embedding = await predictor.run({style_image: styleTensor});
            const encoded = embedding["mobilenet_conv/Conv/BiasAdd"];
            const styled = await transfer.run({content_image: contentTensor, "mobilenet_conv/Conv/BiasAdd": encoded});
            rows.push({ms: performance.now() - then, ...compare(styled[transfer.outputNames[0]].data, expected)});
        }
        await predictor.release();
        await transfer.release();
        results.styleOnnx = {rows, pass: rows.every(row =>
            row.max <= thresholds.style.native_wasm_rgb_max_absolute_error &&
            row.mean <= thresholds.style.native_wasm_rgb_mean_absolute_error)};
    }
    return results;
};
