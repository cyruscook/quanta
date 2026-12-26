export function defaultGradient(type, width, height) {
  const center = [width / 2, height / 2];
  if (type === "gradient") {
    return { type, start: [center[0], height * 0.7], end: [center[0], height * 0.3] };
  }
  return {
    type: "radial_gradient", version: 1, center,
    radii: [width * 0.36, height * 0.32], rotation_degrees: 0, feather: 0.7,
  };
}

function angle(geometry) {
  return (geometry.rotation_degrees ?? 0) * Math.PI / 180;
}

export function handles(geometry) {
  if (geometry.type === "gradient") {
    const { start, end } = geometry;
    const center = start.map((value, i) => (value + end[i]) / 2);
    return [{ name: "start", point: start }, { name: "center", point: center }, { name: "end", point: end }];
  }
  const { center: [x, y], radii: [rx, ry] } = geometry;
  const a = angle(geometry), c = Math.cos(a), s = Math.sin(a);
  return [
    { name: "center", point: [x, y] },
    { name: "rx", point: [x + rx * c, y + rx * s] },
    { name: "ry", point: [x - ry * s, y + ry * c] },
  ];
}

export function hitHandle(geometry, [x, y], scale) {
  let closest = null;
  let distance = 15 / scale;
  for (const { name, point: [px, py] } of handles(geometry)) {
    const d = Math.hypot(px - x, py - y);
    if (d < distance) {
      closest = name;
      distance = d;
    }
  }
  return closest;
}

const clamp = (value, min, max) => Math.max(min, Math.min(max, value));

export function moveHandle(geometry, handle, point, width, height) {
  const [x, y] = [clamp(point[0], 0, width), clamp(point[1], 0, height)];
  if (geometry.type === "gradient") {
    const { start, end } = geometry;
    if (handle === "center") {
      const delta = [x, y].map((value, i) => clamp(
        value - (start[i] + end[i]) / 2,
        -Math.min(start[i], end[i]), (i ? height : width) - Math.max(start[i], end[i]),
      ));
      const shift = (p) => p.map((v, i) => v + delta[i]);
      return { ...geometry, start: shift(start), end: shift(end) };
    }
    const other = handle === "start" ? end : start;
    return x === other[0] && y === other[1] ? geometry : { ...geometry, [handle]: [x, y] };
  }

  if (handle === "center") {
    return { ...geometry, center: [Math.min(x, width - 0.001), Math.min(y, height - 0.001)] };
  }
  const dx = point[0] - geometry.center[0], dy = point[1] - geometry.center[1];
  const [rx, ry] = geometry.radii;
  if (handle === "rx") {
    if (dx === 0 && dy === 0) return geometry;
    return {
      ...geometry, radii: [Math.hypot(dx, dy), ry],
      rotation_degrees: Math.atan2(dy, dx) * 180 / Math.PI,
    };
  }
  const a = angle(geometry);
  const radius = Math.abs(dy * Math.cos(a) - dx * Math.sin(a));
  return { ...geometry, radii: [rx, Math.max(0.5, radius)] };
}

export function drawGuides(ctx, geometry, scale) {
  const unit = 1 / scale;
  const controls = handles(geometry);
  ctx.save();
  function stroke(dashed = false) {
    ctx.setLineDash(dashed ? [5 * unit, 4 * unit] : []);
    ctx.strokeStyle = "rgba(0,0,0,0.55)";
    ctx.lineWidth = 2.5 * unit;
    ctx.stroke();
    ctx.strokeStyle = "#fff";
    ctx.lineWidth = unit;
    ctx.stroke();
  }
  if (geometry.type === "gradient") {
    const { start, end } = geometry;
    const dx = end[0] - start[0], dy = end[1] - start[1];
    const k = Math.hypot(ctx.canvas.width, ctx.canvas.height) / Math.hypot(dx, dy);
    ctx.beginPath();
    ctx.moveTo(...start);
    ctx.lineTo(...end);
    stroke();
    for (const { name, point: [x, y] } of controls) {
      ctx.beginPath();
      ctx.moveTo(x - dy * k, y + dx * k);
      ctx.lineTo(x + dy * k, y - dx * k);
      stroke(name === "center");
    }
  } else {
    const { center, radii: [rx, ry], feather } = geometry;
    for (const level of (feather === 0 ? [0] : [0, 0.5, 1])) {
      const ratio = 1 - level * feather;
      if (ratio <= 0) continue;
      ctx.beginPath();
      ctx.ellipse(...center, rx * ratio, ry * ratio, angle(geometry), 0, 2 * Math.PI);
      stroke(level === 0.5);
    }
    ctx.beginPath();
    ctx.moveTo(...center);
    ctx.lineTo(...controls[1].point);
    stroke(true);
  }
  ctx.setLineDash([]);
  ctx.lineWidth = 1.5 * unit;
  for (const { name, point } of controls) {
    ctx.beginPath();
    ctx.arc(...point, (name === "center" ? 6 : 5) * unit, 0, 2 * Math.PI);
    ctx.fillStyle = name === "start" ? "#171717" : name === "center" ? "#888" : "#fff";
    ctx.fill();
    ctx.strokeStyle = name === "end" || name === "rx" || name === "ry" ? "#171717" : "#fff";
    ctx.stroke();
  }
  ctx.restore();
}
