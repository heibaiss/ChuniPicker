(() => {
  "use strict";

  const state = {
    songs: [],
    versions: [],
    categories: [],
    selectedVersions: new Set(),
    selectedCategories: new Set(),
    onlyWe: false,
    sortBy: "default",
    query: "",
    selectedSong: null,
    gameStatus: null,
    versionsExpanded: true,
  };

  const els = {
    backdrop: document.getElementById("mate-backdrop"),
    header: document.getElementById("arcade-header"),
    summary: document.getElementById("catalog-summary"),
    toggleStyleBtn: document.getElementById("toggle-style-btn"),
    searchInput: document.getElementById("search-input"),
    clearSearchBtn: document.getElementById("clear-search-btn"),
    versionPills: document.getElementById("version-pills"),
    toggleVersionsBtn: document.getElementById("toggle-versions-btn"),
    verSelectedBadge: document.getElementById("ver-selected-badge"),
    categoryPills: document.getElementById("category-pills"),
    weToggle: document.getElementById("we-toggle"),
    sortSelect: document.getElementById("sort-select"),
    resetBtn: document.getElementById("reset-filters-btn"),
    resultCount: document.getElementById("result-count"),
    songList: document.getElementById("song-list"),
    emptyState: document.getElementById("empty-state"),
    toastRegion: document.getElementById("toast-region"),
    ariaLive: document.getElementById("aria-live-fallback"),
  };

  const FALLBACK_JACKET =
    "data:image/svg+xml," +
    encodeURIComponent(
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 80"><rect width="80" height="80" fill="#14223a"/><text x="40" y="45" text-anchor="middle" font-size="12" fill="#ffcf28" font-family="sans-serif">CHUNI</text></svg>'
    );

  /* Official CHUNITHM Genre Accent Colors matching 7 categories */
  const CAT_COLORS = {
    0: "#ef476f", // POPS & ANIME
    2: "#10b981", // niconico
    3: "#3b82f6", // 東方Project
    6: "#f59e0b", // VARIETY
    7: "#ec4899", // イロドリミドリ
    9: "#f97316", // ゲキマイ
    5: "#8b5cf6", // ORIGINAL
  };

  /* 22 official version logo coordinates in 1024x1024 CHU_UI_Common_Select_genre_00_v10 */
  const VER_COLS_X = [5, 210, 409, 615];
  const VER_ROWS_Y = [12, 168, 322, 482, 654, 812];
  const VER_CELL_W = 202;
  const VER_CELL_H = 146;

  function applyVersionSprite(el, verId) {
    if (verId < 0 || verId >= 22) return false;
    const col = Math.floor(verId / 6);
    const row = verId % 6;
    const sx = VER_COLS_X[col];
    const sy = VER_ROWS_Y[row];
    const boxW = 46;
    const boxH = 30;
    const scale = Math.min(boxW / VER_CELL_W, boxH / VER_CELL_H);
    const bgSize = (1024 * scale).toFixed(2);
    const offX = ((boxW - VER_CELL_W * scale) / 2 - sx * scale).toFixed(2);
    const offY = ((boxH - VER_CELL_H * scale) / 2 - sy * scale).toFixed(2);
    el.style.backgroundSize = `${bgSize}px ${bgSize}px`;
    el.style.backgroundPosition = `${offX}px ${offY}px`;
    return true;
  }

  /* Kana -> Hiragana & NFKC + Kanji normalization */
  const JP_SC_MAP = {
    "東": "东", "楽": "乐", "響": "响", "桜": "樱", "竜": "龙", "龍": "龙",
    "悪": "恶", "業": "业", "剣": "剑", "黒": "黑", "蒼": "苍", "紅": "红",
    "銀": "银", "鉄": "铁", "鋼": "钢", "風": "风", "雲": "云", "電": "电",
    "車": "车", "飛": "飞", "鳥": "鸟", "魚": "鱼", "獣": "兽", "夢": "梦",
    "愛": "爱", "恋": "恋", "涙": "泪", "終": "终", "絶": "绝", "無": "无",
    "調": "调", "賛": "赞", "連": "连", "撃": "击", "辺": "边", "転": "转",
    "変": "变", "読": "读", "写": "写", "体": "体", "国": "国", "学": "学",
    "会": "会", "万": "万", "為": "为", "従": "从", "時": "时", "間": "间",
    "関": "关", "開": "开", "門": "门", "問": "问", "題": "题", "難": "难",
    "線": "线", "緑": "绿", "藍": "蓝", "黄": "黄", "輝": "辉", "閃": "闪",
    "鏡": "镜", "鎖": "锁", "銃": "枪", "弾": "弹", "壊": "坏", "滅": "灭",
    "遠": "远", "記": "记", "憶": "忆", "約": "约", "運": "运", "跡": "迹",
    "現": "现", "実": "实", "仮": "假", "過": "过", "鳴": "鸣", "輪": "轮",
    "覚": "觉", "釈": "释", "喚": "唤", "願": "愿", "声": "声", "葉": "叶",
    "語": "语", "伝": "传", "説": "说", "話": "话", "歴": "历", "姫": "姬",
    "聖": "圣", "霊": "灵", "華": "华", "嵐": "岚", "園": "园", "鍵": "键",
    "焼": "烧", "脳": "脑", "漿": "浆", "強": "强", "勝": "胜", "負": "负",
    "戦": "战", "闘": "斗", "動": "动", "気": "气", "陽": "阳", "陰": "阴",
    "暁": "晓", "霧": "雾", "氷": "冰", "焔": "焰", "蓮": "莲", "対": "对",
    "双": "双", "幾": "几", "隣": "邻", "砕": "碎", "残": "残", "創": "创",
    "復": "复", "帰": "归", "罪": "罪", "罰": "罚", "審": "审", "絆": "绊",
    "繋": "系", "継": "继", "続": "续", "極": "极", "鳳": "凤", "獅": "狮",
    "鶴": "鹤", "亀": "龟", "鯨": "鲸", "様": "样", "達": "达", "僕": "仆",
    "誰": "谁", "偽": "伪", "絵": "绘", "画": "画", "闇": "暗", "発": "发",
    "髪": "发", "歯": "齿", "傷": "伤", "臓": "脏", "仏": "佛", "貝": "贝",
    "穀": "谷", "麦": "麦", "湯": "汤", "長": "长", "広": "广",
    "軽": "轻", "遅": "迟", "満": "满", "個": "个", "組": "组", "番": "番",
    "号": "号", "数": "数", "計": "计", "増": "增", "減": "减", "並": "并",
    "揃": "齐", "離": "离", "結": "结", "断": "断", "潰": "溃", "墜": "坠",
    "駆": "驱", "歩": "步", "進": "进", "逃": "逃", "斬": "斩", "凍": "冻",
    "閉": "闭", "隠": "隐", "見": "见", "観": "观", "視": "视", "聴": "听",
    "聞": "闻", "触": "触", "識": "识", "習": "习", "悩": "恼", "驚": "惊",
    "喜": "喜", "遊": "游", "戯": "戏", "競": "竞", "敗": "败", "働": "动",
    "脱": "脱", "装": "装", "飾": "饰", "掃": "扫", "築": "筑", "設": "设",
    "書": "书", "録": "录", "訳": "译", "証": "证", "窓": "窗", "館": "馆",
    "郷": "乡", "場": "场", "処": "处", "橋": "桥", "駅": "站", "艦": "舰",
    "機": "机", "砲": "炮", "槍": "枪", "鎧": "铠", "紋": "纹", "帯": "带",
    "針": "针", "糸": "丝", "縄": "绳", "鐘": "钟", "鈴": "铃", "紙": "纸",
    "冊": "册", "巻": "卷", "頁": "页", "詩": "诗", "詞": "词", "節": "节",
  };

  const KANA_ROMAJI = {
    "きゃ": "kya", "きゅ": "kyu", "きょ": "kyo",
    "しゃ": "sha", "しゅ": "shu", "しょ": "sho",
    "ちゃ": "cha", "ちゅ": "chu", "ちょ": "cho",
    "にゃ": "nya", "にゅ": "nyu", "にょ": "nyo",
    "ひゃ": "hya", "ひゅ": "hyu", "ひょ": "hyo",
    "みゃ": "mya", "みゅ": "myu", "みょ": "myo",
    "りゃ": "rya", "りゅ": "ryu", "りょ": "ryo",
    "ぎゃ": "gya", "ぎゅ": "gyu", "ぎょ": "gyo",
    "じゃ": "ja",  "じゅ": "ju",  "じょ": "jo",
    "びゃ": "bya", "びゅ": "byu", "びょ": "byo",
    "ぴゃ": "pya", "ぴゅ": "pyu", "ぴょ": "pyo",
    "あ": "a", "い": "i", "う": "u", "え": "e", "お": "o",
    "か": "ka", "き": "ki", "く": "ku", "け": "ke", "こ": "ko",
    "さ": "sa", "し": "shi", "す": "su", "せ": "se", "そ": "so",
    "た": "ta", "ち": "chi", "つ": "tsu", "て": "te", "と": "to",
    "な": "na", "に": "ni", "ぬ": "nu", "ね": "ne", "の": "no",
    "は": "ha", "ひ": "hi", "ふ": "fu", "へ": "he", "ほ": "ho",
    "ま": "ma", "み": "mi", "む": "mu", "め": "me", "も": "mo",
    "や": "ya", "ゆ": "yu", "よ": "yo",
    "ら": "ra", "り": "ri", "る": "ru", "れ": "re", "ろ": "ro",
    "わ": "wa", "を": "wo", "ん": "n",
    "が": "ga", "ぎ": "gi", "ぐ": "gu", "げ": "ge", "ご": "go",
    "ざ": "za", "じ": "ji", "ず": "zu", "ぜ": "ze", "ぞ": "zo",
    "だ": "da", "ぢ": "ji", "づ": "zu", "で": "de", "ど": "do",
    "ば": "ba", "び": "bi", "ぶ": "bu", "べ": "be", "ぼ": "bo",
    "ぱ": "pa", "ぴ": "pi", "ぷ": "pu", "ぺ": "pe", "ぽ": "po",
    "ぁ": "a", "ぃ": "i", "ぅ": "u", "ぇ": "e", "ぉ": "o",
    "ゃ": "ya", "ゅ": "yu", "ょ": "yo", "ゔ": "vu"
  };

  function toHiragana(str) {
    const nfkc = str.normalize("NFKC").toLowerCase();
    let out = "";
    for (let i = 0; i < nfkc.length; i++) {
      const code = nfkc.charCodeAt(i);
      out += (code >= 0x30a1 && code <= 0x30f6) ? String.fromCharCode(code - 0x60) : nfkc[i];
    }
    return out;
  }

  function kanaToRomaji(text) {
    const hira = toHiragana(text);
    let out = "";
    for (let i = 0; i < hira.length; i++) {
      const ch = hira[i];
      if (ch === "っ" && i + 1 < hira.length) {
        const rom = KANA_ROMAJI[hira.slice(i + 1, i + 3)] || KANA_ROMAJI[hira[i + 1]] || "";
        if (rom) out += rom[0];
        continue;
      }
      if (ch === "ー" && out.length) continue;
      const two = hira.slice(i, i + 2);
      if (i + 1 < hira.length && KANA_ROMAJI[two]) {
        out += KANA_ROMAJI[two];
        i++;
      } else if (KANA_ROMAJI[ch]) {
        out += KANA_ROMAJI[ch];
      } else {
        out += ch;
      }
    }
    return out;
  }

  function normalizeQuery(str) {
    const nfkc = str.normalize("NFKC").toLowerCase();
    let out = "";
    for (let i = 0; i < nfkc.length; i++) {
      let ch = nfkc[i];
      const code = ch.charCodeAt(0);
      if (code >= 0x30a1 && code <= 0x30f6) {
        ch = String.fromCharCode(code - 0x60);
      } else if (JP_SC_MAP[ch]) {
        ch = JP_SC_MAP[ch];
      }
      out += ch;
    }
    return out;
  }

  function buildSongSearchFields(songs, aliasesMap) {
    for (const song of songs) {
      const extraAliases = (aliasesMap && aliasesMap[String(song.id)]) || song.aliases || [];
      if (extraAliases.length && (!song.aliases || !song.aliases.length)) {
        song.aliases = extraAliases;
      }
      const romaji = kanaToRomaji(`${song.title} ${song.artist}`).replace(/[^a-z0-9\s]/g, " ");
      const parts = [
        String(song.id),
        `#${song.id}`,
        normalizeQuery(song.title || ""),
        normalizeQuery(song.artist || ""),
        (song.sort || "").toLowerCase(),
        romaji,
        extraAliases.map((a) => normalizeQuery(a)).join(" "),
      ].filter(Boolean);
      song.q = parts.join(" | ");
    }
  }

  function isSubsequence(needle, haystack) {
    let i = 0;
    for (let j = 0; j < haystack.length && i < needle.length; j++) {
      if (haystack[j] === needle[i]) i++;
    }
    return i === needle.length;
  }

  function editDistanceAtMost2(a, b) {
    const la = a.length;
    const lb = b.length;
    if (Math.abs(la - lb) > 2) return 3;
    const dp = Array.from({ length: lb + 1 }, (_, j) => j);
    for (let i = 1; i <= la; i++) {
      let prev = dp[0];
      dp[0] = i;
      let rowMin = dp[0];
      for (let j = 1; j <= lb; j++) {
        const cur = dp[j];
        if (a[i - 1] === b[j - 1]) {
          dp[j] = prev;
        } else {
          dp[j] = 1 + Math.min(prev, dp[j], dp[j - 1]);
        }
        prev = cur;
        if (dp[j] < rowMin) rowMin = dp[j];
      }
      if (rowMin > 2) return 3;
    }
    return dp[lb];
  }

  function scoreSong(song, tokens, rawNorm) {
    if (!tokens.length) return 1;
    const q = song.q;
    const titleNorm = normalizeQuery(song.title);
    const idNorm = rawNorm.replace(/^#/, "");
    let score = 0;

    if (String(song.id) === idNorm) score += 200;
    else if (titleNorm === rawNorm) score += 160;
    else if (titleNorm.startsWith(rawNorm)) score += 110;
    else if (titleNorm.includes(rawNorm)) score += 80;

    let wordsCache = null;
    for (const tok of tokens) {
      if (q.includes(tok)) {
        score += 35;
        continue;
      }
      const compactTok = tok.replace(/[^a-z0-9\u4e00-\u9fff\u3040-\u309f]/g, "");
      if (compactTok.length >= 2 && isSubsequence(compactTok, q)) {
        score += 14;
        continue;
      }
      if (compactTok.length >= 3) {
        if (!wordsCache) {
          wordsCache = q.split(/[\s|/_-]+/).filter((w) => w.length >= 2);
        }
        const maxDist = compactTok.length >= 6 ? 2 : 1;
        let fuzzyHit = false;
        for (const w of wordsCache) {
          if (Math.abs(w.length - compactTok.length) > maxDist) continue;
          if (editDistanceAtMost2(compactTok, w) <= maxDist) {
            fuzzyHit = true;
            break;
          }
        }
        if (fuzzyHit) {
          score += 10;
          continue;
        }
      }
      return 0;
    }
    return score;
  }

  function announce(msg) {
    if (typeof document.ariaNotify === "function") {
      document.ariaNotify(msg);
    } else if (els.ariaLive) {
      els.ariaLive.textContent = msg;
    }
  }

  function showToast(message, kind = "info") {
    const prevFocus = document.activeElement;
    const toast = document.createElement("div");
    toast.className = `toast-item is-${kind}`;
    toast.setAttribute("popover", "manual");

    const textEl = document.createElement("div");
    textEl.className = "toast-msg";
    textEl.textContent = message;

    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "toast-close";
    closeBtn.setAttribute("popovertargetaction", "hide");
    closeBtn.textContent = "关闭";

    let timer = null;
    let paused = false;

    const dismiss = () => {
      if (timer) clearTimeout(timer);
      const wasFocused = toast.contains(document.activeElement);
      try {
        if (typeof toast.hidePopover === "function" && toast.matches(":popover-open")) {
          toast.hidePopover();
        }
      } catch (_) {}
      toast.classList.remove("is-open");
      toast.remove();
      if (wasFocused) {
        const nextBtn = els.toastRegion.querySelector(".toast-close");
        if (nextBtn) nextBtn.focus();
        else if (prevFocus && typeof prevFocus.focus === "function") prevFocus.focus();
      }
    };

    closeBtn.addEventListener("click", dismiss);
    toast.addEventListener("focusin", () => {
      paused = true;
      if (timer) clearTimeout(timer);
    });
    toast.addEventListener("focusout", () => {
      paused = false;
      timer = setTimeout(dismiss, 2800);
    });

    toast.append(textEl, closeBtn);
    els.toastRegion.appendChild(toast);

    while (els.toastRegion.children.length > 3) {
      els.toastRegion.firstElementChild.remove();
    }

    try {
      if (typeof toast.showPopover === "function") {
        toast.showPopover();
      } else {
        toast.classList.add("is-open");
      }
    } catch (_) {
      toast.classList.add("is-open");
    }

    announce(message);
    if (!paused) {
      timer = setTimeout(dismiss, 3600);
    }
  }

  function updateVersionBadge() {
    const count = state.selectedVersions.size;
    if (count > 0) {
      els.verSelectedBadge.hidden = false;
      els.verSelectedBadge.textContent = `已选 ${count} 个版本`;
    } else {
      els.verSelectedBadge.hidden = true;
    }
  }

  function renderPills() {
    els.versionPills.innerHTML = "";
    for (const v of state.versions) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "ver-chip";
      btn.setAttribute("aria-pressed", state.selectedVersions.has(v.id) ? "true" : "false");
      btn.title = v.name;

      const logo = document.createElement("span");
      logo.className = "ver-logo";
      logo.setAttribute("aria-hidden", "true");
      if (!applyVersionSprite(logo, v.id)) {
        logo.hidden = true;
      }

      const label = document.createElement("span");
      label.textContent = v.name;

      btn.append(logo, label);
      btn.addEventListener("click", () => {
        if (state.selectedVersions.has(v.id)) state.selectedVersions.delete(v.id);
        else state.selectedVersions.add(v.id);
        btn.setAttribute("aria-pressed", state.selectedVersions.has(v.id) ? "true" : "false");
        updateVersionBadge();
        applyFiltersAndRender();
      });
      els.versionPills.appendChild(btn);
    }

    els.categoryPills.innerHTML = "";
    for (const c of state.categories) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "genre-tab";
      btn.style.setProperty("--cat-color", CAT_COLORS[c.id] || "#14223a");
      btn.textContent = c.name;
      btn.setAttribute("aria-pressed", state.selectedCategories.has(c.id) ? "true" : "false");
      btn.addEventListener("click", () => {
        if (state.selectedCategories.has(c.id)) state.selectedCategories.delete(c.id);
        else state.selectedCategories.add(c.id);
        btn.setAttribute("aria-pressed", state.selectedCategories.has(c.id) ? "true" : "false");
        applyFiltersAndRender();
      });
      els.categoryPills.appendChild(btn);
    }
    updateVersionBadge();
  }

  function getBoxTheme(song) {
    const d = song.diffs || {};
    if (d.worldsend) return { cls: "box-we", accent: "#14b8a6", lv: d.worldsend.lv || "WE" };
    if (d.ultima) return { cls: "box-ult", accent: "#ef2836", lv: d.ultima.lv || "" };
    if (d.master) return { cls: "box-mas", accent: "#9228dc", lv: d.master.lv || "" };
    if (d.expert) return { cls: "box-exp", accent: "#ef2836", lv: d.expert.lv || "" };
    if (d.advanced) return { cls: "box-adv", accent: "#ff8c12", lv: d.advanced.lv || "" };
    if (d.basic) return { cls: "box-basic", accent: "#00b878", lv: d.basic.lv || "" };
    return { cls: "box-basic", accent: "#00b878", lv: "" };
  }

  function createCardLevelBox(lvStr) {
    const box = document.createElement("div");
    box.className = "card-level-box";
    box.setAttribute("aria-hidden", "true");

    const lbl = document.createElement("span");
    lbl.className = "card-level-lbl";
    lbl.textContent = "LEVEL";

    const num = document.createElement("span");
    num.className = "card-level-num";
    const text = String(lvStr);
    if (text.endsWith("+")) {
      num.append(document.createTextNode(text.slice(0, -1)));
      const plus = document.createElement("sup");
      plus.className = "card-level-plus";
      plus.textContent = "+";
      num.appendChild(plus);
    } else {
      num.textContent = text;
    }

    box.append(lbl, num);
    return box;
  }

  function buildDiffBadges(diffs) {
    const order = [
      ["basic", "BAS", "diff-basic"],
      ["advanced", "ADV", "diff-advanced"],
      ["expert", "EXP", "diff-expert"],
      ["master", "MAS", "diff-master"],
      ["ultima", "ULT", "diff-ultima"],
      ["worldsend", "WE", "diff-we"],
    ];
    const frag = document.createDocumentFragment();
    for (const [k, label, cls] of order) {
      const d = diffs[k];
      if (!d) continue;
      const span = document.createElement("span");
      span.className = `diff-badge ${cls}`;
      span.textContent =
        k === "worldsend"
          ? `WE ${d.lv}${"★".repeat(Math.min(d.stars || 0, 5))}`
          : `${label} ${d.lv}`;
      frag.appendChild(span);
    }
    return frag;
  }

  function selectSong(song) {
    state.selectedSong = song;
    for (const card of els.songList.querySelectorAll(".song-card.is-selected")) {
      card.classList.remove("is-selected");
    }
    const active = els.songList.querySelector(`[data-song-id="${song.id}"]`);
    if (active) active.classList.add("is-selected");
  }

  async function requestSong(song, cardBtn = null) {
    if (!song) return;
    selectSong(song);
    const btn = cardBtn || els.songList.querySelector(`[data-song-id="${song.id}"] .btn-card-jump`);
    if (btn) {
      if (btn._resetTimer) clearTimeout(btn._resetTimer);
      btn.disabled = true;
      btn.classList.remove("is-ok", "is-err", "is-warn");
      btn.classList.add("is-pending");
    }

    try {
      const resp = await fetch("/api/request", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ music_id: song.id }),
      });
      const data = await resp.json();
      if (data.ok) {
        if (btn) {
          btn.classList.remove("is-pending");
          btn.classList.add("is-ok");
        }
        showToast(`已跳转: ${song.title}`, "ok");
      } else {
        const msg = data.message || "点歌失败";
        if (btn) {
          btn.classList.remove("is-pending");
          btn.classList.add("is-err");
        }
        showToast(msg, data.code === "NOT_IN_SELECT" || data.code === "GAME_OFFLINE" ? "warn" : "err");
      }
    } catch (_) {
      if (btn) {
        btn.classList.remove("is-pending");
        btn.classList.add("is-err");
      }
      showToast("网络错误：无法连接到 ChuniPicker", "err");
    } finally {
      if (btn) {
        btn.disabled = false;
        btn.classList.remove("is-pending");
        btn._resetTimer = setTimeout(() => {
          if (document.contains(btn)) {
            btn.classList.remove("is-ok", "is-err");
          }
        }, 2000);
      }
    }
  }

  function applyFiltersAndRender() {
    const rawNorm = normalizeQuery(state.query.trim());
    const tokens = rawNorm ? rawNorm.split(/\s+/).filter(Boolean) : [];
    const hasVer = state.selectedVersions.size > 0;
    const hasCat = state.selectedCategories.size > 0;

    const matched = [];
    for (const song of state.songs) {
      if (hasVer && !state.selectedVersions.has(song.ver)) continue;
      if (hasCat && !song.cats.some((c) => state.selectedCategories.has(c))) continue;
      if (state.onlyWe && !song.we) continue;

      const s = scoreSong(song, tokens, rawNorm);
      if (s <= 0) continue;
      matched.push({ song, score: s });
    }

    if (tokens.length > 0 && state.sortBy === "default") {
      matched.sort((a, b) => b.score - a.score || a.song.id - b.song.id);
    } else if (state.sortBy === "const-desc") {
      matched.sort((a, b) => b.song.maxConst - a.song.maxConst || a.song.id - b.song.id);
    } else if (state.sortBy === "const-asc") {
      matched.sort((a, b) => a.song.maxConst - b.song.maxConst || a.song.id - b.song.id);
    } else if (state.sortBy === "title-asc") {
      matched.sort((a, b) => a.song.title.localeCompare(b.song.title, "ja"));
    } else if (state.sortBy === "ver-desc") {
      matched.sort((a, b) => b.song.ver - a.song.ver || a.song.id - b.song.id);
    }

    els.resultCount.textContent = `${matched.length} / ${state.songs.length} 首`;
    els.songList.innerHTML = "";

    if (matched.length === 0) {
      els.emptyState.hidden = false;
      return;
    }
    els.emptyState.hidden = true;

    const limit = Math.min(matched.length, 400);
    const frag = document.createDocumentFragment();
    for (let i = 0; i < limit; i++) {
      const { song } = matched[i];
      const theme = getBoxTheme(song);
      const card = document.createElement("article");
      card.className = "song-card" + (i >= 12 ? " song-card-deferred" : "");
      if (state.selectedSong && state.selectedSong.id === song.id) {
        card.classList.add("is-selected");
      }
      card.dataset.songId = String(song.id);
      card.style.setProperty("--card-accent", theme.accent);
      card.tabIndex = 0;

      const stage = document.createElement("div");
      stage.className = `card-box-stage ${theme.cls}`;

      const img = document.createElement("img");
      img.className = "card-jacket";
      img.width = 150;
      img.height = 150;
      img.loading = i < 12 ? "eager" : "lazy";
      img.decoding = "async";
      img.alt = song.title;
      img.src = `/api/jacket/${song.id}`;
      img.onerror = () => {
        img.src = FALLBACK_JACKET;
      };

      const idBadge = document.createElement("span");
      idBadge.className = "card-id-badge";
      idBadge.textContent = `#${song.id}`;

      stage.append(img, idBadge);
      if (theme.lv) {
        stage.appendChild(createCardLevelBox(theme.lv));
      }

      const body = document.createElement("div");
      body.className = "card-body";

      const title = document.createElement("h2");
      title.className = "song-title";
      title.textContent = song.title;

      const artist = document.createElement("div");
      artist.className = "song-artist";
      artist.textContent = song.artist;

      const tags = document.createElement("div");
      tags.className = "song-tags";
      const verTag = document.createElement("span");
      verTag.className = "tag-ver";
      verTag.textContent = song.verName;
      tags.appendChild(verTag);
      for (const cname of song.catNames) {
        const catTag = document.createElement("span");
        catTag.className = "tag-cat";
        catTag.textContent = cname;
        tags.appendChild(catTag);
      }

      body.append(title, artist, tags);

      const footer = document.createElement("div");
      footer.className = "card-footer";

      const diffRow = document.createElement("div");
      diffRow.className = "diff-row";
      diffRow.appendChild(buildDiffBadges(song.diffs));

      const reqBtn = document.createElement("button");
      reqBtn.type = "button";
      reqBtn.className = "btn-card-jump";
      reqBtn.textContent = "PLAY";
      reqBtn.setAttribute("aria-label", `点歌 ${song.title}`);
      reqBtn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        requestSong(song, reqBtn);
      });

      footer.append(diffRow, reqBtn);

      card.addEventListener("click", () => selectSong(song));
      card.addEventListener("dblclick", () => requestSong(song, reqBtn));
      card.addEventListener("keydown", (ev) => {
        if (ev.key === "Enter" || ev.key === " ") {
          ev.preventDefault();
          selectSong(song);
        }
      });

      card.append(stage, body, footer);
      frag.appendChild(card);
    }

    if (matched.length > limit) {
      const hint = document.createElement("div");
      hint.className = "empty-state";
      hint.textContent = `当前仅展示前 ${limit} 首匹配结果，请输入更精确的关键词或使用版本/分类筛选。`;
      frag.appendChild(hint);
    }

    els.songList.appendChild(frag);
  }

  function setupMobileHeaderScroll() {
    if (!els.header || !window.matchMedia) return;
    const mobileMq = window.matchMedia("(max-width: 768px)");
    let lastY = Math.max(0, window.scrollY || 0);
    let ticking = false;

    const update = () => {
      ticking = false;
      if (!mobileMq.matches) {
        els.header.classList.remove("is-hidden");
        return;
      }
      const curY = Math.max(0, window.scrollY || 0);
      if (document.activeElement === els.searchInput || curY <= 16) {
        els.header.classList.remove("is-hidden");
        lastY = curY;
        return;
      }
      const delta = curY - lastY;
      const headerH = els.header.offsetHeight || 110;
      if (delta > 16 && curY > headerH) {
        els.header.classList.add("is-hidden");
        lastY = curY;
      } else if (delta < -8) {
        els.header.classList.remove("is-hidden");
        lastY = curY;
      }
    };

    window.addEventListener(
      "scroll",
      () => {
        if (!ticking) {
          ticking = true;
          requestAnimationFrame(update);
        }
      },
      { passive: true }
    );
    window.addEventListener(
      "resize",
      () => {
        if (!mobileMq.matches) {
          els.header.classList.remove("is-hidden");
        }
        lastY = Math.max(0, window.scrollY || 0);
      },
      { passive: true }
    );
  }

  let searchDebounce = null;
  els.searchInput.addEventListener("input", () => {
    state.query = els.searchInput.value;
    els.clearSearchBtn.hidden = state.query.length === 0;
    if (searchDebounce) clearTimeout(searchDebounce);
    searchDebounce = setTimeout(applyFiltersAndRender, 60);
  });

  els.clearSearchBtn.addEventListener("click", () => {
    els.searchInput.value = "";
    state.query = "";
    els.clearSearchBtn.hidden = true;
    applyFiltersAndRender();
    els.searchInput.focus();
  });

  els.toggleVersionsBtn.addEventListener("click", () => {
    state.versionsExpanded = !state.versionsExpanded;
    els.versionPills.hidden = !state.versionsExpanded;
    els.toggleVersionsBtn.setAttribute("aria-expanded", state.versionsExpanded ? "true" : "false");
    els.toggleVersionsBtn.textContent = state.versionsExpanded ? "收回" : "展开";
  });

  els.weToggle.addEventListener("click", () => {
    state.onlyWe = !state.onlyWe;
    els.weToggle.setAttribute("aria-pressed", state.onlyWe ? "true" : "false");
    applyFiltersAndRender();
  });

  els.sortSelect.addEventListener("change", () => {
    state.sortBy = els.sortSelect.value;
    applyFiltersAndRender();
  });

  els.resetBtn.addEventListener("click", () => {
    state.selectedVersions.clear();
    state.selectedCategories.clear();
    state.onlyWe = false;
    state.sortBy = "default";
    state.query = "";
    els.searchInput.value = "";
    els.clearSearchBtn.hidden = true;
    els.sortSelect.value = "default";
    els.weToggle.setAttribute("aria-pressed", "false");
    renderPills();
    applyFiltersAndRender();
  });

  function setupUiStyleToggle() {
    const srvStyle = document.documentElement.dataset.serverStyle;
    let isArcade = srvStyle
      ? srvStyle === "arcade"
      : document.documentElement.dataset.uiStyle === "arcade";
    if (!srvStyle && !isArcade) {
      try {
        isArcade = localStorage.getItem("chunipicker_ui_style") === "arcade";
      } catch (_) {}
    }

    const sync = () => {
      if (isArcade) {
        document.documentElement.dataset.uiStyle = "arcade";
      } else {
        delete document.documentElement.dataset.uiStyle;
      }
      if (els.toggleStyleBtn) {
        els.toggleStyleBtn.setAttribute("aria-pressed", isArcade ? "true" : "false");
        els.toggleStyleBtn.setAttribute(
          "aria-label",
          isArcade ? "切换风格（当前：街机）" : "切换风格（当前：扁平化）"
        );
        els.toggleStyleBtn.title = isArcade ? "切换到扁平化" : "切换到街机";
      }
    };

    sync();
    if (!els.toggleStyleBtn) return;

    els.toggleStyleBtn.addEventListener("click", () => {
      isArcade = !isArcade;
      const styleName = isArcade ? "arcade" : "flat";
      try {
        localStorage.setItem("chunipicker_ui_style", styleName);
      } catch (_) {}
      sync();
      fetch("/api/ui-style", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ style: styleName }),
      }).catch(() => {});
    });
  }

  async function init() {
    setupUiStyleToggle();
    setupMobileHeaderScroll();
    const verAtlasProbe = new Image();
    verAtlasProbe.onerror = () => {
      els.versionPills.classList.add("no-ver-sprites");
    };
    verAtlasProbe.src = "/api/asset/versions.png?v=2";
    if (window.matchMedia && window.matchMedia("(max-width: 640px)").matches) {
      state.versionsExpanded = false;
      els.versionPills.hidden = true;
      els.toggleVersionsBtn.setAttribute("aria-expanded", "false");
      els.toggleVersionsBtn.textContent = "展开";
    }
    try {
      const [songsResp, aliasesResp] = await Promise.all([
        fetch("/api/songs"),
        fetch("/api/aliases").catch(() => null),
      ]);
      const data = await songsResp.json();
      let aliasesMap = null;
      if (aliasesResp && aliasesResp.ok) {
        aliasesMap = await aliasesResp.json().catch(() => null);
      }
      state.songs = data.songs || [];
      buildSongSearchFields(state.songs, aliasesMap);
      state.versions = data.versions || [];
      state.categories = data.categories || [];
      els.summary.textContent = `全曲库 ${state.songs.length} 首已就绪`;
      renderPills();
      applyFiltersAndRender();
    } catch (_) {
      els.summary.textContent = "曲库加载失败";
      showToast("无法加载曲库，请检查 ChuniPicker 服务器状态", "err");
    }
  }

  init();
})();
