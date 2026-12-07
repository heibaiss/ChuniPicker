(() => {
  const canvas = document.getElementById("mate-bg-canvas");
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  const BAM_TO_RAD = (Math.PI * 2) / 65536;
  const reduceMotionMq = window.matchMedia
    ? window.matchMedia("(prefers-reduced-motion: reduce)")
    : null;

  let scene = null;
  let texCanvases = [];
  let cropCache = new Map();
  let tintCache = new Map();
  let fallbackBg = "#14223a";
  let specialIds = {
    top: new Set(),
    bottom: new Set(),
    hasEdgePair: false,
    comment: -1,
    windows: -1,
  };

  let rafId = 0;
  let resizeQueued = false;
  let startMs = 0;
  let pausedElapsedMs = 0;
  let isPaused = false;
  let targetCw = 0;
  let targetCh = 0;
  let cw = 0;
  let ch = 0;
  let viewScale = 1;
  let edgeDeltaY = 0;
  let bottomBarScene = 0;
  let commentShiftX = 0;
  let windowsShiftX = 0;

  function fetchJsonWithRetry(url, retries) {
    return fetch(url, { cache: "no-cache" })
      .then((r) => {
        if (!r.ok) throw new Error("HTTP " + r.status);
        return r.json();
      })
      .catch((err) => {
        if (retries > 0) {
          return new Promise((res) => setTimeout(res, 250)).then(() =>
            fetchJsonWithRetry(url, retries - 1)
          );
        }
        throw err;
      });
  }

  function decodeMaskShift(mask) {
    if (!mask) return [0, 0];
    let shift = 0;
    let m = mask >>> 0;
    while ((m & 1) === 0 && shift < 32) {
      m >>>= 1;
      shift++;
    }
    return [shift, m];
  }

  function extractMasked(val, shift, maxv) {
    if (maxv === 0) return 0;
    const v = (val >>> shift) & maxv;
    return ((v * 255 + (maxv >>> 1)) / maxv) | 0;
  }

  function decodeDdsToCanvas(buf) {
    if (!buf || buf.byteLength < 128) return null;
    const dv = new DataView(buf);
    if (dv.getUint32(0, true) !== 0x20534444 || dv.getUint32(4, true) !== 124) {
      return null;
    }

    const h = dv.getUint32(12, true);
    const w = dv.getUint32(16, true);
    if (w === 0 || h === 0 || w > 4096 || h > 4096) return null;

    const pfFlags = dv.getUint32(80, true);
    const fourCC = dv.getUint32(84, true);
    const rgbBits = dv.getUint32(88, true);
    const rMask = dv.getUint32(92, true);
    const gMask = dv.getUint32(96, true);
    const bMask = dv.getUint32(100, true);
    const aMask = dv.getUint32(104, true);

    let dataOff = 128;
    if ((pfFlags & 4) !== 0 && fourCC === 0x30315844) {
      dataOff += 20;
    }
    if (dataOff >= buf.byteLength) return null;

    const u8 = new Uint8Array(buf);
    const rgba = new Uint8ClampedArray(w * h * 4);

    if ((pfFlags & 4) !== 0) {
      const isBc1 = fourCC === 0x31545844; // DXT1
      const isBc2 = fourCC === 0x33545844; // DXT3
      const isBc3 = fourCC === 0x35545844; // DXT5
      if (!isBc1 && !isBc2 && !isBc3) return null;

      const blkStride = isBc1 ? 8 : 16;
      const bw = (w + 3) >> 2;
      const bh = (h + 3) >> 2;
      if (dataOff + bw * bh * blkStride > buf.byteLength) return null;

      const palR = new Uint8Array(4);
      const palG = new Uint8Array(4);
      const palB = new Uint8Array(4);
      const palA = new Uint8Array(4);
      const aPal = new Uint8Array(8);
      const alphas = new Uint8Array(16);

      for (let by = 0; by < bh; by++) {
        for (let bx = 0; bx < bw; bx++) {
          const blkOff = dataOff + (by * bw + bx) * blkStride;
          const cOff = isBc1 ? blkOff : blkOff + 8;

          if (isBc2) {
            for (let i = 0; i < 8; i++) {
              const byte = u8[blkOff + i];
              alphas[i * 2] = (byte & 0x0f) * 17;
              alphas[i * 2 + 1] = ((byte >>> 4) & 0x0f) * 17;
            }
          } else if (isBc3) {
            const a0 = u8[blkOff];
            const a1 = u8[blkOff + 1];
            aPal[0] = a0;
            aPal[1] = a1;
            if (a0 > a1) {
              for (let i = 1; i <= 6; i++) {
                aPal[i + 1] = (((7 - i) * a0 + i * a1 + 3) / 7) | 0;
              }
            } else {
              for (let i = 1; i <= 4; i++) {
                aPal[i + 1] = (((5 - i) * a0 + i * a1 + 2) / 5) | 0;
              }
              aPal[6] = 0;
              aPal[7] = 255;
            }
            const lo = u8[blkOff + 2] | (u8[blkOff + 3] << 8) | (u8[blkOff + 4] << 16);
            const hi = u8[blkOff + 5] | (u8[blkOff + 6] << 8) | (u8[blkOff + 7] << 16);
            for (let i = 0; i < 8; i++) {
              alphas[i] = aPal[(lo >>> (i * 3)) & 7];
              alphas[8 + i] = aPal[(hi >>> (i * 3)) & 7];
            }
          }

          const c0 = u8[cOff] | (u8[cOff + 1] << 8);
          const c1 = u8[cOff + 2] | (u8[cOff + 3] << 8);
          const lut =
            (u8[cOff + 4] |
              (u8[cOff + 5] << 8) |
              (u8[cOff + 6] << 16) |
              (u8[cOff + 7] << 24)) >>>
            0;

          const r0 = ((((c0 >>> 11) & 31) * 255 + 15) / 31) | 0;
          const g0 = ((((c0 >>> 5) & 63) * 255 + 31) / 63) | 0;
          const b0 = (((c0 & 31) * 255 + 15) / 31) | 0;
          const r1 = ((((c1 >>> 11) & 31) * 255 + 15) / 31) | 0;
          const g1 = ((((c1 >>> 5) & 63) * 255 + 31) / 63) | 0;
          const b1 = (((c1 & 31) * 255 + 15) / 31) | 0;

          palR[0] = r0; palG[0] = g0; palB[0] = b0; palA[0] = 255;
          palR[1] = r1; palG[1] = g1; palB[1] = b1; palA[1] = 255;

          if (!isBc1 || c0 > c1) {
            palR[2] = ((2 * r0 + r1 + 1) / 3) | 0;
            palG[2] = ((2 * g0 + g1 + 1) / 3) | 0;
            palB[2] = ((2 * b0 + b1 + 1) / 3) | 0;
            palA[2] = 255;
            palR[3] = ((r0 + 2 * r1 + 1) / 3) | 0;
            palG[3] = ((g0 + 2 * g1 + 1) / 3) | 0;
            palB[3] = ((b0 + 2 * b1 + 1) / 3) | 0;
            palA[3] = 255;
          } else {
            palR[2] = (r0 + r1) >> 1;
            palG[2] = (g0 + g1) >> 1;
            palB[2] = (b0 + b1) >> 1;
            palA[2] = 255;
            palR[3] = 0; palG[3] = 0; palB[3] = 0; palA[3] = 0;
          }

          for (let py = 0; py < 4; py++) {
            const sy = by * 4 + py;
            if (sy >= h) break;
            for (let px = 0; px < 4; px++) {
              const sx = bx * 4 + px;
              if (sx >= w) break;
              const idx = py * 4 + px;
              const ci = (lut >>> (idx * 2)) & 3;
              const d = (sy * w + sx) * 4;
              rgba[d] = palR[ci];
              rgba[d + 1] = palG[ci];
              rgba[d + 2] = palB[ci];
              rgba[d + 3] = isBc1 ? palA[ci] : alphas[idx];
            }
          }
        }
      }
    } else if ((pfFlags & 0x40) !== 0 && (rgbBits === 16 || rgbBits === 24 || rgbBits === 32)) {
      const bpp = rgbBits >> 3;
      if (dataOff + w * h * bpp > buf.byteLength) return null;
      const [rs, rm] = decodeMaskShift(rMask);
      const [gs, gm] = decodeMaskShift(gMask);
      const [bs, bm] = decodeMaskShift(bMask);
      const [as, am] = decodeMaskShift(aMask);
      for (let y = 0; y < h; y++) {
        for (let x = 0; x < w; x++) {
          const s = dataOff + (y * w + x) * bpp;
          let val = 0;
          if (bpp === 2) val = u8[s] | (u8[s + 1] << 8);
          else if (bpp === 3) val = u8[s] | (u8[s + 1] << 8) | (u8[s + 2] << 16);
          else val = dv.getUint32(s, true);
          const d = (y * w + x) * 4;
          rgba[d] = extractMasked(val, rs, rm);
          rgba[d + 1] = extractMasked(val, gs, gm);
          rgba[d + 2] = extractMasked(val, bs, bm);
          rgba[d + 3] = aMask ? extractMasked(val, as, am) : 255;
        }
      }
    } else {
      return null;
    }

    const off = document.createElement("canvas");
    off.width = w;
    off.height = h;
    const octx = off.getContext("2d");
    if (!octx) return null;
    octx.putImageData(new ImageData(rgba, w, h), 0, 0);
    return off;
  }

  function loadDdsWithRetry(url, retries) {
    return fetch(url)
      .then((r) => {
        if (!r.ok) throw new Error("HTTP " + r.status);
        return r.arrayBuffer();
      })
      .then((buf) => decodeDdsToCanvas(buf))
      .catch(() => {
        if (retries > 0) {
          return new Promise((res) => setTimeout(res, 250)).then(() =>
            loadDdsWithRetry(url, retries - 1)
          );
        }
        return null;
      });
  }

  function identifyStructuralNodes(sc) {
    const nodes = sc.nodes || [];
    const childMap = new Int32Array(nodes.length).fill(-1);
    function markParents(cid, pid) {
      if (cid < 0 || cid >= nodes.length) return;
      childMap[cid] = pid;
      const n = nodes[cid];
      if (n.ch >= 0) markParents(n.ch, cid);
      if (n.sb >= 0) markParents(n.sb, pid);
    }
    if (nodes.length > 0) markParents(0, -1);

    const topIds = new Set();
    const bottomIds = new Set();
    let commentId = -1;
    let windowsId = -1;

    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i];
      const name = String(n.n || "").toLowerCase();
      const pname = childMap[i] >= 0 ? String(nodes[childMap[i]].n || "").toLowerCase() : "";
      if (name === "comment" && pname === "frame" && commentId < 0) {
        commentId = i;
      } else if (name === "windows" && pname === "frame" && windowsId < 0) {
        windowsId = i;
      } else if (
        (name === "top" && (pname === "color" || pname === "frame")) ||
        name === "top_line" ||
        name === "top_text"
      ) {
        topIds.add(i);
      } else if (
        (name === "bottom" && (pname === "color" || pname === "frame")) ||
        name === "bottom_line" ||
        name === "bottom_text"
      ) {
        bottomIds.add(i);
      }
    }
    specialIds = {
      top: topIds,
      bottom: bottomIds,
      hasEdgePair: topIds.size > 0 && bottomIds.size > 0,
      comment: commentId,
      windows: windowsId,
    };
  }

  function detectFallbackBg(sc, canvases) {
    if (!sc) return "#14223a";
    const nodes = sc.nodes || [];
    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i];
      if (
        n.kind === 1 &&
        n.tex < 0 &&
        n.w >= sc.w * 0.7 &&
        n.h >= sc.h * 0.7 &&
        n.vc &&
        n.vc[0] &&
        n.vc[0][0] >= 200
      ) {
        return `rgb(${n.vc[0][1]},${n.vc[0][2]},${n.vc[0][3]})`;
      }
    }
    for (let i = 0; i < canvases.length; i++) {
      const c = canvases[i];
      if (!c || c.width < sc.w * 0.5 || c.height < sc.h * 0.5) continue;
      try {
        const octx = c.getContext("2d");
        if (octx) {
          const d = octx.getImageData(2, 2, 1, 1).data;
          if (d[3] >= 200) {
            return `rgb(${d[0]},${d[1]},${d[2]})`;
          }
        }
      } catch (_) {}
    }
    return "#14223a";
  }

  function getCropSource(tid, crid) {
    if (tid < 0 || tid >= texCanvases.length) return null;
    const img = texCanvases[tid];
    const tex = scene.textures[tid];
    if (!img || !tex) return null;
    const crop = tex.crops[crid];
    if (!crop) return null;

    const iw = img.width || tex.w;
    const ih = img.height || tex.h;
    const rx = tex.w > 0 ? iw / tex.w : 1;
    const ry = tex.h > 0 ? ih / tex.h : 1;

    const [x0, y0, x1, y1] = crop;
    if (x1 <= tex.w && y1 <= tex.h) {
      return {
        img,
        sx: x0 * rx,
        sy: y0 * ry,
        sw: (x1 - x0) * rx,
        sh: (y1 - y0) * ry,
        tiled: false,
      };
    }

    const key = tid + ":" + crid;
    let cached = cropCache.get(key);
    if (!cached) {
      const tw = Math.max(1, x1 - x0);
      const th = Math.max(1, y1 - y0);
      const off = document.createElement("canvas");
      off.width = tw;
      off.height = th;
      const octx = off.getContext("2d");
      if (octx) {
        for (let py = 0; py < th; py += ih) {
          for (let px = 0; px < tw; px += iw) {
            octx.drawImage(img, px, py);
          }
        }
      }
      cached = { img: off, sx: 0, sy: 0, sw: tw, sh: th, tiled: true };
      cropCache.set(key, cached);
    }
    return cached;
  }

  function getTintedSprite(tid, crid, r, g, b) {
    const src = getCropSource(tid, crid);
    if (!src) return null;
    if (r === 255 && g === 255 && b === 255) return src;

    const key = tid + ":" + crid + ":" + r + "," + g + "," + b;
    let cached = tintCache.get(key);
    if (!cached) {
      const cw = Math.max(1, Math.round(src.sw));
      const ch2 = Math.max(1, Math.round(src.sh));
      const off = document.createElement("canvas");
      off.width = cw;
      off.height = ch2;
      const octx = off.getContext("2d");
      if (octx) {
        octx.drawImage(src.img, src.sx, src.sy, src.sw, src.sh, 0, 0, cw, ch2);
        octx.globalCompositeOperation = "multiply";
        octx.fillStyle = `rgb(${r},${g},${b})`;
        octx.fillRect(0, 0, cw, ch2);
        octx.globalCompositeOperation = "destination-in";
        octx.drawImage(src.img, src.sx, src.sy, src.sw, src.sh, 0, 0, cw, ch2);
      }
      cached = { img: off, sx: 0, sy: 0, sw: cw, sh: ch2 };
      tintCache.set(key, cached);
    }
    return cached;
  }

  function evalTrack(tr, frame) {
    const span = tr.f1 - tr.f0;
    const t = span > 0 ? tr.f0 + ((((frame - tr.f0) % span) + span) % span) : tr.f0;
    const fs = tr.f;
    const vs = tr.v;
    const len = fs.length;
    if (len === 0) return 0;
    if (t <= fs[0]) return vs[0];
    if (t >= fs[len - 1]) return vs[len - 1];

    for (let k = 0; k < len - 1; k++) {
      const f0 = fs[k];
      const f1 = fs[k + 1];
      if (t >= f0 && t <= f1) {
        const dt = f1 - f0;
        if (dt <= 0) return vs[k];
        const u = (t - f0) / dt;
        const itp = tr.i[k];
        if (itp === 0) return vs[k];
        if (itp === 2) {
          const u2 = u * u;
          const u3 = u2 * u;
          const m0 = (tr.ot[k] || 0) * dt;
          const m1 = (tr.it[k + 1] || 0) * dt;
          return (
            (2 * u3 - 3 * u2 + 1) * vs[k] +
            (u3 - 2 * u2 + u) * m0 +
            (-2 * u3 + 3 * u2) * vs[k + 1] +
            (u3 - u2) * m1
          );
        }
        return vs[k] + (vs[k + 1] - vs[k]) * u;
      }
    }
    return vs[len - 1];
  }

  function drawQuadColor(cL, cR, ox, oy, w, h, alpha) {
    const aL = (cL[0] / 255) * alpha;
    const aR = (cR[0] / 255) * alpha;
    if (aL <= 0.002 && aR <= 0.002) return;
    ctx.globalAlpha = 1;
    if (cL[0] === cR[0] && cL[1] === cR[1] && cL[2] === cR[2] && cL[3] === cR[3]) {
      ctx.fillStyle = `rgba(${cL[1]},${cL[2]},${cL[3]},${aL.toFixed(4)})`;
    } else {
      const grad = ctx.createLinearGradient(ox, 0, ox + w, 0);
      grad.addColorStop(0, `rgba(${cL[1]},${cL[2]},${cL[3]},${aL.toFixed(4)})`);
      grad.addColorStop(1, `rgba(${cR[1]},${cR[2]},${cR[3]},${aR.toFixed(4)})`);
      ctx.fillStyle = grad;
    }
    ctx.fillRect(ox, oy, w, h);
  }

  function drawSprite(tid, crid, col, ox, oy, w, h) {
    const a = col[0] / 255;
    if (a <= 0.002 || w <= 0 || h <= 0) return;
    const spr = getTintedSprite(tid, crid, col[1], col[2], col[3]);
    if (!spr) return;
    ctx.globalAlpha = a;
    ctx.drawImage(spr.img, spr.sx, spr.sy, spr.sw, spr.sh, ox, oy, w, h);
  }

  function drawNode(cid, frame, pCol) {
    if (cid < 0 || cid >= scene.nodes.length) return;
    const n = scene.nodes[cid];

    let tx = n.tx;
    let ty = n.ty;
    let rz = n.rz;
    let sx = n.sx;
    let sy = n.sy;
    let c0 = n.col[0];
    const c1 = n.col[1];
    const c2 = n.col[2];
    const c3 = n.col[3];

    if (n.tr) {
      for (let i = 0; i < n.tr.length; i++) {
        const tr = n.tr[i];
        const v = evalTrack(tr, frame);
        if (tr.tp === 0) tx = v;
        else if (tr.tp === 1) ty = v;
        else if (tr.tp === 5) rz = v;
        else if (tr.tp === 6) sx = v;
        else if (tr.tp === 7) sy = v;
        else if (tr.tp === 21) c0 = Math.max(0, Math.min(255, Math.round(v * 255)));
      }
    }

    if (specialIds.hasEdgePair) {
      if (edgeDeltaY > 0) {
        if (specialIds.top.has(cid)) ty -= edgeDeltaY;
        else if (specialIds.bottom.has(cid)) ty += edgeDeltaY + bottomBarScene;
      } else if (bottomBarScene > 0 && specialIds.bottom.has(cid)) {
        ty += bottomBarScene;
      }
    }
    if (commentShiftX !== 0 && cid === specialIds.comment) tx += commentShiftX;
    if (windowsShiftX !== 0 && cid === specialIds.windows) tx += windowsShiftX;

    const wCol = [
      (pCol[0] * c0) / 255,
      (pCol[1] * c1) / 255,
      (pCol[2] * c2) / 255,
      (pCol[3] * c3) / 255,
    ];

    ctx.save();
    ctx.translate(tx, -ty);
    if (rz !== 0) ctx.rotate(-rz * BAM_TO_RAD);
    if (sx !== 1 || sy !== 1) ctx.scale(sx, sy);

    if (wCol[0] > 0.5 && n.kind !== 0) {
      if (n.kind === 1) {
        if (n.tex < 0) {
          const vc = n.vc || [[255, 255, 255, 255], [255, 255, 255, 255]];
          const L = [
            (wCol[0] * vc[0][0]) / 255,
            Math.round((wCol[1] * vc[0][1]) / 255),
            Math.round((wCol[2] * vc[0][2]) / 255),
            Math.round((wCol[3] * vc[0][3]) / 255),
          ];
          const v2 = vc[1] || vc[0];
          const R = [
            (wCol[0] * v2[0]) / 255,
            Math.round((wCol[1] * v2[1]) / 255),
            Math.round((wCol[2] * v2[2]) / 255),
            Math.round((wCol[3] * v2[3]) / 255),
          ];
          drawQuadColor(L, R, -n.px, -n.py, n.w, n.h, 1);
        } else {
          const vc0 = n.vc && n.vc[0] ? n.vc[0] : [255, 255, 255, 255];
          const col = [
            Math.round((wCol[0] * vc0[0]) / 255),
            Math.round((wCol[1] * vc0[1]) / 255),
            Math.round((wCol[2] * vc0[2]) / 255),
            Math.round((wCol[3] * vc0[3]) / 255),
          ];
          drawSprite(n.tex, n.crop || 0, col, -n.px, -n.py, n.w, n.h);
        }
      } else if (n.kind === 2 && n.sl) {
        const vc0 = n.vc && n.vc[0] ? n.vc[0] : [255, 255, 255, 255];
        const baseCol = [
          (wCol[0] * vc0[0]) / 255,
          (wCol[1] * vc0[1]) / 255,
          (wCol[2] * vc0[2]) / 255,
          (wCol[3] * vc0[3]) / 255,
        ];
        let curX = -n.px;
        for (let si = 0; si < n.sl.length; si++) {
          const [sw, sh, stid, scrid, scol] = n.sl[si];
          const hh = sh > 0 ? sh : n.h;
          const col = [
            Math.round((baseCol[0] * scol[0]) / 255),
            Math.round((baseCol[1] * scol[1]) / 255),
            Math.round((baseCol[2] * scol[2]) / 255),
            Math.round((baseCol[3] * scol[3]) / 255),
          ];
          drawSprite(stid, scrid, col, curX, -n.py, sw, hh);
          curX += sw;
        }
      }
    }

    if (wCol[0] > 0.5 && n.ch >= 0) {
      drawNode(n.ch, frame, wCol);
    }
    ctx.restore();

    if (n.sb >= 0) {
      drawNode(n.sb, frame, pCol);
    }
  }

  function updateLayout() {
    const vw = Math.max(1, window.innerWidth || document.documentElement.clientWidth || 1280);
    const vh = Math.max(1, window.innerHeight || document.documentElement.clientHeight || 720);
    const rawDpr = Math.min(window.devicePixelRatio || 1, 1.5);
    const dpr = Math.min(rawDpr, 1920 / Math.max(vw, vh));

    targetCw = Math.max(1, Math.round(vw * dpr));
    targetCh = Math.max(1, Math.round(vh * dpr));

    if (!scene) return;
    const cssScale = Math.max(vw / scene.w, vh / scene.h);
    viewScale = cssScale * dpr;

    const visHalfW = vw / 2 / cssScale;
    const visHalfH = vh / 2 / cssScale;
    edgeDeltaY = Math.max(0, scene.h / 2 - visHalfH);

    const isQr = document.body.classList.contains("qr-body");
    bottomBarScene = isQr ? 0 : 6 / cssScale;

    if (visHalfW < 620) {
      commentShiftX = specialIds.comment >= 0 ? (620 - visHalfW) * 0.68 : 0;
      windowsShiftX = specialIds.windows >= 0 ? -(620 - visHalfW) * 0.35 : 0;
    } else {
      commentShiftX = 0;
      windowsShiftX = 0;
    }
  }

  function currentFrame(now) {
    if (!scene) return 0;
    if (reduceMotionMq && reduceMotionMq.matches) return 120;
    const elapsedMs = isPaused
      ? pausedElapsedMs
      : startMs
      ? now - startMs
      : pausedElapsedMs;
    return ((elapsedMs / 1000) * (scene.fps || 60)) % (scene.frames || 6000);
  }

  function renderFrame(frame) {
    if (!scene || targetCw <= 0 || targetCh <= 0) return;
    if (canvas.width !== targetCw || canvas.height !== targetCh) {
      canvas.width = targetCw;
      canvas.height = targetCh;
    }
    cw = targetCw;
    ch = targetCh;

    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.globalAlpha = 1;
    ctx.fillStyle = fallbackBg;
    ctx.fillRect(0, 0, cw, ch);

    ctx.translate(cw / 2, ch / 2);
    ctx.scale(viewScale, viewScale);
    drawNode(0, frame, [255, 255, 255, 255]);
  }

  function tick(now) {
    rafId = 0;
    if (isPaused || !scene) return;
    if (!startMs) startMs = now - pausedElapsedMs;
    const frame = currentFrame(now);
    renderFrame(frame);
    if (!reduceMotionMq || !reduceMotionMq.matches) {
      rafId = requestAnimationFrame(tick);
    }
  }

  function startLoop() {
    if (rafId || isPaused || !scene) return;
    if (reduceMotionMq && reduceMotionMq.matches) {
      renderFrame(120);
      return;
    }
    startMs = performance.now() - pausedElapsedMs;
    rafId = requestAnimationFrame(tick);
  }

  function pauseLoop() {
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
    if (startMs) {
      pausedElapsedMs = performance.now() - startMs;
    }
  }

  document.addEventListener("visibilitychange", () => {
    if (document.hidden) {
      isPaused = true;
      pauseLoop();
    } else {
      isPaused = false;
      startLoop();
    }
  });

  if (reduceMotionMq && typeof reduceMotionMq.addEventListener === "function") {
    reduceMotionMq.addEventListener("change", () => {
      pauseLoop();
      startLoop();
    });
  }

  window.addEventListener("resize", () => {
    if (resizeQueued) return;
    resizeQueued = true;
    requestAnimationFrame(() => {
      resizeQueued = false;
      updateLayout();
      if (scene) {
        renderFrame(currentFrame(performance.now()));
      }
    });
  });

  updateLayout();

  fetchJsonWithRetry("/api/bg-scene", 2)
    .then(async (sc) => {
      scene = sc;
      identifyStructuralNodes(scene);
      updateLayout();
      const loaded = await Promise.all(
        (scene.textures || []).map((t) => loadDdsWithRetry(`/api/dds/${t.key}.dds`, 2))
      );
      texCanvases = loaded;
      fallbackBg = detectFallbackBg(scene, texCanvases);
      document.documentElement.style.setProperty("--backdrop-bg", fallbackBg);
      cropCache.clear();
      tintCache.clear();
      if (!document.hidden) {
        isPaused = false;
        startLoop();
      } else {
        isPaused = true;
      }
    })
    .catch((err) => {
      console.warn("[ChuniPicker] Failed to load Surfride scene:", err);
    });
})();
