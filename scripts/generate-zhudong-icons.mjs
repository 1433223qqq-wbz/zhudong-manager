#!/usr/bin/env node
/**
 * 诛冬AI管家（Zhudong AI Manager）品牌图标与安装包视觉资产生成脚本
 *
 * 基于官网矢量标识 `../docs/docs-assets/shu-logo.svg`（相对项目根目录）生成全平台图标与安装包视觉资产：
 *   1. 全平台应用图标（默认高对比「暖曜黑金 Warm Obsidian & Burnished Amber-Gold」圆角底板）：
 *      - icons/32x32.png, 64x64.png, 128x128.png, 128x128@2x.png, icon.png
 *      - icons/icon.icns (macOS)
 *      - icons/Square*Logo.png, StoreLogo.png (Windows MSIX/Appx)
 *   2. Windows 原生兼容 `icons/icon.ico`：
 *      - 16/24/32/48/64 帧采用无压缩 32-bit BGRA Windows DIB BMP（含 1-bit AND Mask）
 *      - 256 帧采用 PNG（符合 Vista–Win11 规范，100% 兼容 NSIS 3.x / WiX / Explorer / 任务栏）
 *   3. Windows NSIS 安装向导 24-bit 无压缩 BMP 位图：
 *      - icons/nsis-header.bmp  (150×57)
 *      - icons/nsis-sidebar.bmp (164×314)
 *   4. macOS 菜单栏单色模板图标（纯黑 #000000 + 透明底）：
 *      - icons/tray/macos/statusTemplate.png        (22×22)
 *      - icons/tray/macos/statusTemplate@2x.png     (44×44)
 *      - icons/tray/macos/statusbar_template_3x.png (66×66)
 *
 * 默认安全策略：
 *   - 不加 `--apply` 时仅输出到预览目录 `src-tauri/icons-zhudong-preview/`，绝不覆盖现有工作图标。
 *   - 确认预览无误后，传入 `--apply` 才会写入 `src-tauri/icons/`。
 *
 * 用法示例：
 *   node scripts/generate-zhudong-icons.mjs --dry-run            # 仅检查路径与命令，不写文件
 *   node scripts/generate-zhudong-icons.mjs                      # 生成到预览目录（默认暖曜黑金）
 *   node scripts/generate-zhudong-icons.mjs --theme ivory        # 生成象牙白预览
 *   node scripts/generate-zhudong-icons.mjs --theme transparent  # 直接使用原始透明 SVG
 *   node scripts/generate-zhudong-icons.mjs --apply              # 正式覆盖 src-tauri/icons/
 */

import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { inflateSync } from 'node:zlib';

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);
const PROJECT_ROOT = resolve(__dirname, '..');

const DEFAULT_SOURCE_SVG = resolve(PROJECT_ROOT, '..', 'docs', 'docs-assets', 'shu-logo.svg');
const PRODUCTION_ICONS_DIR = resolve(PROJECT_ROOT, 'src-tauri', 'icons');
const PREVIEW_ICONS_DIR = resolve(PROJECT_ROOT, 'src-tauri', 'icons-zhudong-preview');
const TAURI_CLI_BIN = resolve(PROJECT_ROOT, 'node_modules', '@tauri-apps', 'cli', 'tauri.js');

const SUPPORTED_THEMES = ['dark', 'dark-gold', 'ivory', 'transparent'];
const ICO_DIB_SIZES = [16, 24, 32, 48, 64];
const ICO_ALL_SIZES = [...ICO_DIB_SIZES, 256];

function printHelp() {
  console.log(`
诛冬AI管家品牌图标与安装包视觉资产生成脚本 (scripts/generate-zhudong-icons.mjs)

选项:
  --source <path>           源 SVG 路径（默认: ${DEFAULT_SOURCE_SVG}）
  --out <dir>               输出图标目录（默认: 预览目录 src-tauri/icons-zhudong-preview）
  --apply                   直接覆盖正式目录 src-tauri/icons（谨慎使用）
  --theme <mode>            底板风格: dark（默认，暖曜黑金）| dark-gold（同 dark）| ivory（象牙白）| transparent（透明原图）
  --dry-run                 仅打印将要生成的 SVG 信息与命令，不执行写入
  -h, --help                显示本帮助信息
`);
}

function parseArgs(argv) {
  const opts = {
    source: DEFAULT_SOURCE_SVG,
    out: null,
    apply: false,
    theme: 'dark',
    dryRun: false,
    help: false,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const requireArgValue = (flag) => {
      const next = argv[i + 1];
      if (next === undefined || next === '' || next.startsWith('-')) {
        console.error(`参数 ${flag} 缺少取值`);
        process.exit(1);
      }
      i += 1;
      return next;
    };

    if (arg === '-h' || arg === '--help') {
      opts.help = true;
    } else if (arg === '--apply') {
      opts.apply = true;
    } else if (arg === '--dry-run') {
      opts.dryRun = true;
    } else if (arg === '--source') {
      opts.source = resolve(requireArgValue('--source'));
    } else if (arg === '--out') {
      opts.out = resolve(requireArgValue('--out'));
    } else if (arg === '--theme') {
      opts.theme = requireArgValue('--theme');
    } else {
      console.error(`未知参数: ${arg}`);
      process.exit(1);
    }
  }

  if (!SUPPORTED_THEMES.includes(opts.theme)) {
    console.error(
      `不支持的 --theme 取值 "${opts.theme}"，可选: ${SUPPORTED_THEMES.join(' | ')}`,
    );
    process.exit(1);
  }

  if (!opts.out) {
    opts.out = opts.apply ? PRODUCTION_ICONS_DIR : PREVIEW_ICONS_DIR;
  }

  return opts;
}

/**
 * 从 shu-logo.svg 提取诛冬轨道几何参数，确保所有衍生视觉资产严格忠实于官网标志比例。
 */
function parseOrbitalGeometry(rawSvg) {
  const canonical = {
    cx: 16,
    cy: 16,
    coreR: 3.2,
    innerR: 9,
    outerR: 14.5,
    satCx: 25,
    satCy: 16,
    satR: 1.6,
  };

  const circles = [];
  const circleRe = /<circle\b([^>]*)\/?>/gi;
  let match = circleRe.exec(rawSvg);
  while (match) {
    const attrs = match[1];
    const num = (name) => {
      const m = attrs.match(new RegExp(`\\b${name}\\s*=\\s*["']([^"']+)["']`, 'i'));
      return m ? Number.parseFloat(m[1]) : Number.NaN;
    };
    const str = (name) => {
      const m = attrs.match(new RegExp(`\\b${name}\\s*=\\s*["']([^"']+)["']`, 'i'));
      return m ? m[1].trim().toLowerCase() : '';
    };
    const cx = num('cx');
    const cy = num('cy');
    const r = num('r');
    const fill = str('fill');
    if (Number.isFinite(cx) && Number.isFinite(cy) && Number.isFinite(r)) {
      circles.push({ cx, cy, r, isRing: fill === 'none' });
    }
    match = circleRe.exec(rawSvg);
  }

  const rings = circles.filter((c) => c.isRing).sort((a, b) => a.r - b.r);
  const solids = circles.filter((c) => !c.isRing).sort((a, b) => b.r - a.r);

  if (rings.length >= 2 && solids.length >= 2) {
    return {
      cx: solids[0].cx,
      cy: solids[0].cy,
      coreR: solids[0].r,
      innerR: rings[0].r,
      outerR: rings[rings.length - 1].r,
      satCx: solids[1].cx,
      satCy: solids[1].cy,
      satR: solids[1].r,
    };
  }

  return canonical;
}

/**
 * 构建 1024×1024 桌面主图标 SVG。
 * 默认 `dark` / `dark-gold` 采用高对比暖曜黑金圆角底板 + 烧金边框 + 暖琥珀光晕，
 * 确保在浅色 Windows 资源管理器与深色 Windows 11 任务栏上（含 16×16 小尺寸）均锐利醒目。
 */
function buildMasterIconSvg(rawSvg, theme) {
  const innerMatch = rawSvg.match(/<svg\b[^>]*>([\s\S]*?)<\/svg>/i);
  if (!innerMatch) {
    throw new Error('源 SVG 格式无效：未找到 <svg>...</svg> 标签');
  }

  if (theme === 'transparent') {
    return rawSvg.replace(/<svg\b([^>]*)>/i, (_match, attrs) => {
      let nextAttrs = attrs;
      if (/\bwidth\s*=/i.test(nextAttrs)) {
        nextAttrs = nextAttrs.replace(/\bwidth\s*=\s*("[^"]*"|'[^']*')/i, 'width="1024"');
      } else {
        nextAttrs += ' width="1024"';
      }
      if (/\bheight\s*=/i.test(nextAttrs)) {
        nextAttrs = nextAttrs.replace(/\bheight\s*=\s*("[^"]*"|'[^']*')/i, 'height="1024"');
      } else {
        nextAttrs += ' height="1024"';
      }
      return `<svg${nextAttrs}>`;
    });
  }

  const innerGraphic = innerMatch[1].trim();

  if (theme === 'ivory') {
    return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
  <defs>
    <linearGradient id="zd-bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#fcfaf6" />
      <stop offset="100%" stop-color="#f3ede2" />
    </linearGradient>
    <radialGradient id="zd-glow" cx="50%" cy="50%" r="48%">
      <stop offset="0%" stop-color="#b45309" stop-opacity="0.09" />
      <stop offset="100%" stop-color="#b45309" stop-opacity="0" />
    </radialGradient>
  </defs>
  <rect x="64" y="64" width="896" height="896" rx="208" ry="208" fill="url(#zd-bg)" stroke="#e5d8c3" stroke-width="14" />
  <circle cx="512" cy="512" r="390" fill="url(#zd-glow)" />
  <g transform="translate(160, 160) scale(22)">
    ${innerGraphic}
  </g>
</svg>
`;
  }

  // 默认：Warm Obsidian & Burnished Amber-Gold（dark / dark-gold）
  const g = parseOrbitalGeometry(rawSvg);
  const scale = 23;
  const tx = 512 - g.cx * scale;
  const ty = 512 - g.cy * scale;

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
  <defs>
    <linearGradient id="zd-obsidian" x1="8%" y1="4%" x2="92%" y2="96%">
      <stop offset="0%" stop-color="#241d17" />
      <stop offset="52%" stop-color="#191410" />
      <stop offset="100%" stop-color="#120e0b" />
    </linearGradient>
    <radialGradient id="zd-ambient" cx="50%" cy="48%" r="46%">
      <stop offset="0%" stop-color="#f59e0b" stop-opacity="0.28" />
      <stop offset="52%" stop-color="#d97706" stop-opacity="0.10" />
      <stop offset="100%" stop-color="#f59e0b" stop-opacity="0" />
    </radialGradient>
    <radialGradient id="zd-core-halo" cx="50%" cy="50%" r="50%">
      <stop offset="0%" stop-color="#fbbf24" stop-opacity="0.52" />
      <stop offset="65%" stop-color="#f59e0b" stop-opacity="0.14" />
      <stop offset="100%" stop-color="#f59e0b" stop-opacity="0" />
    </radialGradient>
    <radialGradient id="zd-core-fill" cx="38%" cy="35%" r="68%">
      <stop offset="0%" stop-color="#fffbeb" />
      <stop offset="52%" stop-color="#fef3c7" />
      <stop offset="100%" stop-color="#fbbf24" />
    </radialGradient>
    <linearGradient id="zd-ring-inner" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#fde68a" />
      <stop offset="48%" stop-color="#fbbf24" />
      <stop offset="100%" stop-color="#f59e0b" />
    </linearGradient>
    <linearGradient id="zd-ring-outer" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#fbbf24" />
      <stop offset="100%" stop-color="#d97706" />
    </linearGradient>
    <radialGradient id="zd-sat-fill" cx="35%" cy="35%" r="70%">
      <stop offset="0%" stop-color="#fef3c7" />
      <stop offset="42%" stop-color="#fbbf24" />
      <stop offset="100%" stop-color="#f59e0b" />
    </radialGradient>
  </defs>

  <!-- 高对比暖曜黑金圆角底板（rx=220，烧金边框 stroke-width=22） -->
  <rect
    x="56"
    y="56"
    width="912"
    height="912"
    rx="220"
    ry="220"
    fill="url(#zd-obsidian)"
    stroke="#d97706"
    stroke-width="22"
  />
  <!-- 内嵌精细金线高光 -->
  <rect
    x="74"
    y="74"
    width="876"
    height="876"
    rx="202"
    ry="202"
    fill="none"
    stroke="#fbbf24"
    stroke-opacity="0.18"
    stroke-width="3"
  />
  <!-- 柔和暖琥珀径向光晕 -->
  <circle cx="512" cy="512" r="408" fill="url(#zd-ambient)" />

  <!-- 诛冬双轨徽标（忠实保留 shu-logo.svg 32×32 轨道坐标系，scale=23 居中） -->
  <g transform="translate(${tx}, ${ty}) scale(${scale})">
    <!-- 外轨道 -->
    <circle
      cx="${g.cx}"
      cy="${g.cy}"
      r="${g.outerR}"
      fill="none"
      stroke="url(#zd-ring-outer)"
      stroke-width="1.45"
      stroke-opacity="0.62"
    />
    <!-- 内轨道 -->
    <circle
      cx="${g.cx}"
      cy="${g.cy}"
      r="${g.innerR}"
      fill="none"
      stroke="url(#zd-ring-inner)"
      stroke-width="1.75"
      stroke-opacity="0.96"
    />
    <!-- 核心柔和光晕与象牙金核 -->
    <circle cx="${g.cx}" cy="${g.cy}" r="${(g.coreR * 1.65).toFixed(2)}" fill="url(#zd-core-halo)" />
    <circle cx="${g.cx}" cy="${g.cy}" r="${(g.coreR * 1.12).toFixed(2)}" fill="url(#zd-core-fill)" />
    <!-- 轨道卫星（微暗底环分离内轨 + 亮琥珀卫星球） -->
    <circle cx="${g.satCx}" cy="${g.satCy}" r="${(g.satR * 1.68).toFixed(2)}" fill="#18130f" fill-opacity="0.88" />
    <circle cx="${g.satCx}" cy="${g.satCy}" r="${(g.satR * 1.32).toFixed(2)}" fill="url(#zd-sat-fill)" />
  </g>
</svg>
`;
}

/**
 * 构建 NSIS 顶部横幅位图源 SVG（150×57，嵌入 150×150 正方形画布顶部供 resvg 1:1 抗锯齿渲染）。
 */
function buildNsisHeaderSvg(g) {
  const scale = 1.2;
  const cxTarget = 120;
  const cyTarget = 27;
  const tx = (cxTarget - g.cx * scale).toFixed(2);
  const ty = (cyTarget - g.cy * scale).toFixed(2);

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 150 150" width="150" height="150">
  <defs>
    <clipPath id="header-clip">
      <rect x="0" y="0" width="150" height="57" />
    </clipPath>
    <linearGradient id="header-bg" x1="0%" y1="0%" x2="100%" y2="0%">
      <stop offset="0%" stop-color="#faf8f4" />
      <stop offset="70%" stop-color="#faf7f0" />
      <stop offset="100%" stop-color="#f6efe3" />
    </linearGradient>
    <radialGradient id="header-aura" cx="80%" cy="46%" r="36%">
      <stop offset="0%" stop-color="#f59e0b" stop-opacity="0.16" />
      <stop offset="100%" stop-color="#f59e0b" stop-opacity="0" />
    </radialGradient>
    <linearGradient id="header-bar" x1="0%" y1="0%" x2="100%" y2="0%">
      <stop offset="0%" stop-color="#f59e0b" stop-opacity="0.22" />
      <stop offset="45%" stop-color="#d97706" stop-opacity="0.85" />
      <stop offset="100%" stop-color="#b45309" stop-opacity="1" />
    </linearGradient>
  </defs>
  <g clip-path="url(#header-clip)">
    <rect x="0" y="0" width="150" height="57" fill="url(#header-bg)" />
    <rect x="0" y="0" width="150" height="57" fill="url(#header-aura)" />
    <!-- 底部琥珀金细条 -->
    <rect x="0" y="54" width="150" height="3" fill="url(#header-bar)" />
    <!-- 右侧诛冬双轨徽标 -->
    <g transform="translate(${tx}, ${ty}) scale(${scale})">
      <circle cx="${g.cx}" cy="${g.cy}" r="${g.outerR}" fill="none" stroke="#b45309" stroke-width="1.25" stroke-opacity="0.36" />
      <circle cx="${g.cx}" cy="${g.cy}" r="${g.innerR}" fill="none" stroke="#d97706" stroke-width="1.45" stroke-opacity="0.78" />
      <circle cx="${g.cx}" cy="${g.cy}" r="${(g.coreR * 1.08).toFixed(2)}" fill="#b45309" />
      <circle cx="${g.satCx}" cy="${g.satCy}" r="${(g.satR * 1.25).toFixed(2)}" fill="#d97706" />
    </g>
  </g>
</svg>
`;
}

/**
 * 构建 NSIS 左侧向导边栏位图源 SVG（164×314，嵌入 314×314 正方形画布左侧供 resvg 1:1 渲染）。
 */
function buildNsisSidebarSvg(g) {
  const scale = 3.55;
  const cxTarget = 81;
  const cyTarget = 128;
  const tx = (cxTarget - g.cx * scale).toFixed(2);
  const ty = (cyTarget - g.cy * scale).toFixed(2);

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 314 314" width="314" height="314">
  <defs>
    <clipPath id="sidebar-clip">
      <rect x="0" y="0" width="164" height="314" />
    </clipPath>
    <linearGradient id="side-obsidian" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#251e18" />
      <stop offset="48%" stop-color="#181411" />
      <stop offset="100%" stop-color="#100c09" />
    </linearGradient>
    <radialGradient id="side-glow" cx="50%" cy="41%" r="58%">
      <stop offset="0%" stop-color="#f59e0b" stop-opacity="0.26" />
      <stop offset="52%" stop-color="#d97706" stop-opacity="0.09" />
      <stop offset="100%" stop-color="#f59e0b" stop-opacity="0" />
    </radialGradient>
    <radialGradient id="side-core-halo" cx="50%" cy="50%" r="50%">
      <stop offset="0%" stop-color="#fbbf24" stop-opacity="0.48" />
      <stop offset="100%" stop-color="#f59e0b" stop-opacity="0" />
    </radialGradient>
    <radialGradient id="side-core-fill" cx="38%" cy="35%" r="68%">
      <stop offset="0%" stop-color="#fffbeb" />
      <stop offset="55%" stop-color="#fef3c7" />
      <stop offset="100%" stop-color="#fbbf24" />
    </radialGradient>
    <linearGradient id="side-ring-inner" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#fde68a" />
      <stop offset="50%" stop-color="#fbbf24" />
      <stop offset="100%" stop-color="#f59e0b" />
    </linearGradient>
    <linearGradient id="side-border" x1="0%" y1="0%" x2="0%" y2="100%">
      <stop offset="0%" stop-color="#b45309" />
      <stop offset="35%" stop-color="#f59e0b" />
      <stop offset="70%" stop-color="#d97706" />
      <stop offset="100%" stop-color="#92400e" />
    </linearGradient>
    <linearGradient id="side-rule" x1="0%" y1="0%" x2="100%" y2="0%">
      <stop offset="0%" stop-color="#d97706" stop-opacity="0" />
      <stop offset="50%" stop-color="#f59e0b" stop-opacity="0.72" />
      <stop offset="100%" stop-color="#d97706" stop-opacity="0" />
    </linearGradient>
  </defs>
  <g clip-path="url(#sidebar-clip)">
    <!-- 深暖曜黑底色 + 琥珀径向微光 -->
    <rect x="0" y="0" width="164" height="314" fill="url(#side-obsidian)" />
    <rect x="0" y="0" width="164" height="314" fill="url(#side-glow)" />

    <!-- 背景装饰微光同心轨道弧（建筑感层次） -->
    <circle cx="18" cy="296" r="76" fill="none" stroke="#d97706" stroke-opacity="0.11" stroke-width="1" />
    <circle cx="18" cy="296" r="118" fill="none" stroke="#d97706" stroke-opacity="0.07" stroke-width="1" />
    <circle cx="148" cy="22" r="56" fill="none" stroke="#f59e0b" stroke-opacity="0.07" stroke-width="1" />

    <!-- 主体烧金双轨徽标 -->
    <g transform="translate(${tx}, ${ty}) scale(${scale})">
      <circle cx="${g.cx}" cy="${g.cy}" r="${g.outerR}" fill="none" stroke="#f59e0b" stroke-width="1.15" stroke-opacity="0.52" />
      <circle cx="${g.cx}" cy="${g.cy}" r="${g.innerR}" fill="none" stroke="url(#side-ring-inner)" stroke-width="1.4" stroke-opacity="0.95" />
      <circle cx="${g.cx}" cy="${g.cy}" r="${(g.coreR * 1.75).toFixed(2)}" fill="url(#side-core-halo)" />
      <circle cx="${g.cx}" cy="${g.cy}" r="${(g.coreR * 1.1).toFixed(2)}" fill="url(#side-core-fill)" />
      <circle cx="${g.satCx}" cy="${g.satCy}" r="${(g.satR * 1.6).toFixed(2)}" fill="#181411" fill-opacity="0.9" />
      <circle cx="${g.satCx}" cy="${g.satCy}" r="${(g.satR * 1.28).toFixed(2)}" fill="#f59e0b" />
      <circle cx="${(g.satCx - 0.35).toFixed(2)}" cy="${(g.satCy - 0.35).toFixed(2)}" r="0.58" fill="#fef3c7" fill-opacity="0.9" />
    </g>

    <!-- 下方极简金线装饰徽记（无字体依赖，适配中英双语向导） -->
    <rect x="34" y="216" width="94" height="1.2" fill="url(#side-rule)" />
    <circle cx="81" cy="216.6" r="2.6" fill="#f59e0b" />
    <circle cx="81" cy="216.6" r="1.1" fill="#fef3c7" />
    <rect x="52" y="227" width="58" height="0.8" fill="url(#side-rule)" opacity="0.55" />

    <!-- 右侧烧金细线边框（x=162..164） -->
    <rect x="162" y="0" width="2" height="314" fill="url(#side-border)" />
  </g>
</svg>
`;
}

/**
 * 构建 macOS 菜单栏单色模板图标 SVG（纯黑 #000000 + 透明底，符合 Apple Template Image 规范）。
 */
function buildMacOsTrayTemplateSvg(g) {
  // 66×66 画布内保留 ~10% 安全边距（对应 22pt 菜单栏中约 18pt 视觉尺寸）
  const scale = 1.82;
  const tx = (33 - g.cx * scale).toFixed(2);
  const ty = (33 - g.cy * scale).toFixed(2);

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 66 66" width="66" height="66">
  <g transform="translate(${tx}, ${ty}) scale(${scale})">
    <circle cx="${g.cx}" cy="${g.cy}" r="${g.outerR}" fill="none" stroke="#000000" stroke-width="1.65" stroke-opacity="0.58" />
    <circle cx="${g.cx}" cy="${g.cy}" r="${g.innerR}" fill="none" stroke="#000000" stroke-width="1.95" stroke-opacity="0.94" />
    <circle cx="${g.cx}" cy="${g.cy}" r="${(g.coreR * 1.12).toFixed(2)}" fill="#000000" />
    <circle cx="${g.satCx}" cy="${g.satCy}" r="${(g.satR * 1.38).toFixed(2)}" fill="#000000" />
  </g>
</svg>
`;
}

// ─── 零依赖纯 Node.js PNG 解码 / Windows ICO & BMP 编码工具 ──────────────────────

const PNG_SIG = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

function paethPredictor(a, b, c) {
  const p = a + b - c;
  const pa = Math.abs(p - a);
  const pb = Math.abs(p - b);
  const pc = Math.abs(p - c);
  if (pa <= pb && pa <= pc) return a;
  if (pb <= pc) return b;
  return c;
}

/**
 * 解码非隔行 8-bit PNG（支持 Gray/RGB/Palette/GrayAlpha/RGBA）为 RGBA Uint8Array。
 */
function decodePngToRgba(pngBuf) {
  if (pngBuf.length < 24 || !pngBuf.subarray(0, 8).equals(PNG_SIG)) {
    throw new Error('无效的 PNG 文件头');
  }

  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = 0;
  let interlace = 0;
  let palette = null;
  let trns = null;
  const idatChunks = [];

  let offset = 8;
  while (offset + 12 <= pngBuf.length) {
    const length = pngBuf.readUInt32BE(offset);
    const type = pngBuf.toString('ascii', offset + 4, offset + 8);
    const dataStart = offset + 8;
    const dataEnd = dataStart + length;
    if (dataEnd + 4 > pngBuf.length) {
      throw new Error(`PNG chunk "${type}" 越界`);
    }
    const data = pngBuf.subarray(dataStart, dataEnd);

    if (type === 'IHDR') {
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      bitDepth = data[8];
      colorType = data[9];
      const compression = data[10];
      const filter = data[11];
      interlace = data[12];
      if (bitDepth !== 8 || compression !== 0 || filter !== 0 || interlace !== 0) {
        throw new Error(
          `暂不支持的 PNG 格式: bitDepth=${bitDepth}, compression=${compression}, filter=${filter}, interlace=${interlace}`,
        );
      }
    } else if (type === 'PLTE') {
      palette = data;
    } else if (type === 'tRNS') {
      trns = data;
    } else if (type === 'IDAT') {
      idatChunks.push(data);
    } else if (type === 'IEND') {
      break;
    }

    offset = dataEnd + 4;
  }

  if (width <= 0 || height <= 0 || idatChunks.length === 0) {
    throw new Error('PNG 缺少有效的 IHDR 或 IDAT 数据');
  }

  const bppByColorType = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 };
  const bpp = bppByColorType[colorType];
  if (!bpp) {
    throw new Error(`不支持的 PNG colorType: ${colorType}`);
  }

  const raw = inflateSync(Buffer.concat(idatChunks));
  const stride = width * bpp;
  const expectedLen = (stride + 1) * height;
  if (raw.length < expectedLen) {
    throw new Error(`PNG 解压后长度不足: ${raw.length} < ${expectedLen}`);
  }

  const rgba = new Uint8Array(width * height * 4);
  let prevRow = new Uint8Array(stride);

  for (let y = 0; y < height; y += 1) {
    const rowStart = y * (stride + 1);
    const filterType = raw[rowStart];
    const currRow = new Uint8Array(stride);

    for (let x = 0; x < stride; x += 1) {
      const byte = raw[rowStart + 1 + x];
      const left = x >= bpp ? currRow[x - bpp] : 0;
      const up = y > 0 ? prevRow[x] : 0;
      const upLeft = x >= bpp && y > 0 ? prevRow[x - bpp] : 0;

      if (filterType === 0) {
        currRow[x] = byte;
      } else if (filterType === 1) {
        currRow[x] = (byte + left) & 0xff;
      } else if (filterType === 2) {
        currRow[x] = (byte + up) & 0xff;
      } else if (filterType === 3) {
        currRow[x] = (byte + ((left + up) >> 1)) & 0xff;
      } else if (filterType === 4) {
        currRow[x] = (byte + paethPredictor(left, up, upLeft)) & 0xff;
      } else {
        throw new Error(`未知的 PNG 扫描行滤波器: ${filterType}`);
      }
    }

    for (let x = 0; x < width; x += 1) {
      const dst = (y * width + x) * 4;
      if (colorType === 6) {
        const src = x * 4;
        rgba[dst] = currRow[src];
        rgba[dst + 1] = currRow[src + 1];
        rgba[dst + 2] = currRow[src + 2];
        rgba[dst + 3] = currRow[src + 3];
      } else if (colorType === 2) {
        const src = x * 3;
        rgba[dst] = currRow[src];
        rgba[dst + 1] = currRow[src + 1];
        rgba[dst + 2] = currRow[src + 2];
        rgba[dst + 3] = 255;
      } else if (colorType === 4) {
        const src = x * 2;
        const v = currRow[src];
        rgba[dst] = v;
        rgba[dst + 1] = v;
        rgba[dst + 2] = v;
        rgba[dst + 3] = currRow[src + 1];
      } else if (colorType === 0) {
        const v = currRow[x];
        rgba[dst] = v;
        rgba[dst + 1] = v;
        rgba[dst + 2] = v;
        rgba[dst + 3] = 255;
      } else if (colorType === 3) {
        if (!palette) {
          throw new Error('索引色 PNG 缺少 PLTE 调色板');
        }
        const idx = currRow[x];
        rgba[dst] = palette[idx * 3] ?? 0;
        rgba[dst + 1] = palette[idx * 3 + 1] ?? 0;
        rgba[dst + 2] = palette[idx * 3 + 2] ?? 0;
        rgba[dst + 3] = trns && idx < trns.length ? trns[idx] : 255;
      }
    }

    prevRow = currRow;
  }

  return { width, height, rgba };
}

/**
 * 将 RGBA 像素编码为 Windows ICO 内部的无压缩 32-bit BGRA DIB BMP（含 1-bit AND Mask）。
 */
function encodeIcoDib32(width, height, rgba) {
  const headerSize = 40;
  const xorSize = width * height * 4;
  const andStride = Math.ceil(width / 32) * 4;
  const andSize = andStride * height;

  const buf = Buffer.alloc(headerSize + xorSize + andSize);

  // BITMAPINFOHEADER (40 bytes, 首 4 字节为 28 00 00 00)
  buf.writeUInt32LE(headerSize, 0);
  buf.writeInt32LE(width, 4);
  buf.writeInt32LE(height * 2, 8); // ICO DIB 高度 = XOR + AND
  buf.writeUInt16LE(1, 12); // biPlanes
  buf.writeUInt16LE(32, 14); // biBitCount
  buf.writeUInt32LE(0, 16); // BI_RGB (无压缩)
  buf.writeUInt32LE(xorSize + andSize, 20); // biSizeImage

  // XOR 像素（自底向上 BGRA）
  let xorOffset = headerSize;
  for (let y = height - 1; y >= 0; y -= 1) {
    for (let x = 0; x < width; x += 1) {
      const src = (y * width + x) * 4;
      const a = rgba[src + 3];
      if (a === 0) {
        buf[xorOffset] = 0;
        buf[xorOffset + 1] = 0;
        buf[xorOffset + 2] = 0;
        buf[xorOffset + 3] = 0;
      } else {
        buf[xorOffset] = rgba[src + 2]; // B
        buf[xorOffset + 1] = rgba[src + 1]; // G
        buf[xorOffset + 2] = rgba[src]; // R
        buf[xorOffset + 3] = a; // A
      }
      xorOffset += 4;
    }
  }

  // AND 掩码（自底向上 1-bit/px，4 字节对齐；bit=1 表示透明）
  const andBase = headerSize + xorSize;
  for (let y = height - 1; y >= 0; y -= 1) {
    const maskRowOffset = andBase + (height - 1 - y) * andStride;
    for (let x = 0; x < width; x += 1) {
      const a = rgba[(y * width + x) * 4 + 3];
      if (a < 128) {
        buf[maskRowOffset + (x >> 3)] |= 0x80 >> (x & 7);
      }
    }
  }

  return buf;
}

/**
 * 从 tauri icon 生成的 icon.ico 中提取按边长索引的 PNG 帧。
 */
function extractPngFramesFromIco(icoPath) {
  const frames = new Map();
  if (!existsSync(icoPath)) return frames;

  const buf = readFileSync(icoPath);
  if (buf.length < 6 || buf.readUInt16LE(2) !== 1) return frames;

  const count = buf.readUInt16LE(4);
  for (let i = 0; i < count; i += 1) {
    const entryOff = 6 + i * 16;
    if (entryOff + 16 > buf.length) break;
    const width = buf[entryOff] || 256;
    const height = buf[entryOff + 1] || 256;
    const bytesInRes = buf.readUInt32LE(entryOff + 8);
    const imageOffset = buf.readUInt32LE(entryOff + 12);
    if (width !== height || imageOffset + bytesInRes > buf.length) continue;
    const payload = buf.subarray(imageOffset, imageOffset + bytesInRes);
    if (payload.length >= 8 && payload.subarray(0, 8).equals(PNG_SIG)) {
      frames.set(width, Buffer.from(payload));
    }
  }
  return frames;
}

/**
 * 组装 Windows Vista–Win11 + NSIS 3.x 完全兼容的 icon.ico：
 *   - 16, 24, 32, 48, 64: 无压缩 32-bit BGRA DIB BMP
 *   - 256: PNG
 */
function buildWindowsIco(pngBySize) {
  const entries = [];
  for (const size of ICO_ALL_SIZES) {
    const pngBuf = pngBySize.get(size);
    if (!pngBuf) {
      throw new Error(`重建 icon.ico 失败：缺少 ${size}×${size} PNG 帧`);
    }
    if (size <= 64) {
      const { width, height, rgba } = decodePngToRgba(pngBuf);
      if (width !== size || height !== size) {
        throw new Error(`ICO 帧尺寸不匹配：期望 ${size}×${size}，实际 ${width}×${height}`);
      }
      entries.push({ size, payload: encodeIcoDib32(width, height, rgba) });
    } else {
      entries.push({ size, payload: pngBuf });
    }
  }

  const dirSize = 6 + entries.length * 16;
  const totalSize = dirSize + entries.reduce((acc, e) => acc + e.payload.length, 0);
  const out = Buffer.alloc(totalSize);

  // ICONDIR
  out.writeUInt16LE(0, 0);
  out.writeUInt16LE(1, 2);
  out.writeUInt16LE(entries.length, 4);

  let dataOffset = dirSize;
  for (let i = 0; i < entries.length; i += 1) {
    const { size, payload } = entries[i];
    const entryOff = 6 + i * 16;
    out[entryOff] = size >= 256 ? 0 : size;
    out[entryOff + 1] = size >= 256 ? 0 : size;
    out[entryOff + 2] = 0; // bColorCount
    out[entryOff + 3] = 0; // bReserved
    out.writeUInt16LE(1, entryOff + 4); // wPlanes
    out.writeUInt16LE(32, entryOff + 6); // wBitCount
    out.writeUInt32LE(payload.length, entryOff + 8);
    out.writeUInt32LE(dataOffset, entryOff + 12);

    payload.copy(out, dataOffset);
    dataOffset += payload.length;
  }

  return out;
}

/**
 * 裁剪 RGBA 缓冲区并编码为 24-bit 无压缩 Windows BMP（BGR 自底向上，每行 4 字节对齐）。
 */
function encodeCroppedRgb24Bmp(img, cropW, cropH, fallbackBgRgb = [0x18, 0x14, 0x11]) {
  if (cropW > img.width || cropH > img.height) {
    throw new Error(`BMP 裁剪尺寸越界: ${cropW}×${cropH} > ${img.width}×${img.height}`);
  }

  const rowStride = (cropW * 3 + 3) & ~3;
  const pixelDataSize = rowStride * cropH;
  const fileSize = 54 + pixelDataSize;
  const buf = Buffer.alloc(fileSize);

  // BITMAPFILEHEADER (14 bytes)
  buf[0] = 0x42; // 'B'
  buf[1] = 0x4d; // 'M'
  buf.writeUInt32LE(fileSize, 2);
  buf.writeUInt16LE(0, 6);
  buf.writeUInt16LE(0, 8);
  buf.writeUInt32LE(54, 10);

  // BITMAPINFOHEADER (40 bytes)
  buf.writeUInt32LE(40, 14);
  buf.writeInt32LE(cropW, 18);
  buf.writeInt32LE(cropH, 22); // 正数 = 自底向上
  buf.writeUInt16LE(1, 26); // biPlanes
  buf.writeUInt16LE(24, 28); // biBitCount (24-bit)
  buf.writeUInt32LE(0, 30); // BI_RGB (无压缩)
  buf.writeUInt32LE(pixelDataSize, 34);
  buf.writeInt32LE(2835, 38); // 72 DPI
  buf.writeInt32LE(2835, 42);
  buf.writeUInt32LE(0, 46);
  buf.writeUInt32LE(0, 50);

  for (let y = cropH - 1; y >= 0; y -= 1) {
    const dstRowStart = 54 + (cropH - 1 - y) * rowStride;
    for (let x = 0; x < cropW; x += 1) {
      const src = (y * img.width + x) * 4;
      const a = img.rgba[src + 3];
      let r = img.rgba[src];
      let g = img.rgba[src + 1];
      let b = img.rgba[src + 2];
      if (a < 255) {
        const inv = 255 - a;
        r = Math.round((r * a + fallbackBgRgb[0] * inv) / 255);
        g = Math.round((g * a + fallbackBgRgb[1] * inv) / 255);
        b = Math.round((b * a + fallbackBgRgb[2] * inv) / 255);
      }
      const dst = dstRowStart + x * 3;
      buf[dst] = b;
      buf[dst + 1] = g;
      buf[dst + 2] = r;
    }
  }

  return buf;
}

function runTauriIcon(args, quiet = false) {
  const result = spawnSync(process.execPath, [TAURI_CLI_BIN, 'icon', ...args], {
    cwd: PROJECT_ROOT,
    stdio: quiet ? 'pipe' : 'inherit',
    shell: false,
    encoding: 'utf8',
  });

  if (result.error) {
    throw new Error(`启动 Tauri CLI 失败: ${result.error.message}`);
  }
  if (result.status !== 0) {
    if (quiet && result.stderr) {
      console.error(result.stderr);
    }
    throw new Error(`tauri icon 执行失败（退出码 ${result.status ?? 'unknown'}）`);
  }
}

function renderSvgToPngs(svgContent, sizes, workDir, label) {
  mkdirSync(workDir, { recursive: true });
  const svgPath = join(workDir, `${label}.svg`);
  writeFileSync(svgPath, svgContent, 'utf8');
  const args = [svgPath, '--output', workDir];
  for (const s of sizes) {
    args.push('-p', String(s));
  }
  runTauriIcon(args, true);
  const out = new Map();
  for (const s of sizes) {
    const pngPath = join(workDir, `${s}x${s}.png`);
    if (!existsSync(pngPath)) {
      throw new Error(`未找到 ${label} 渲染结果: ${pngPath}`);
    }
    out.set(s, readFileSync(pngPath));
  }
  return out;
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    printHelp();
    process.exit(0);
  }

  if (!existsSync(opts.source)) {
    console.error(`❌ 找不到源 SVG 文件: ${opts.source}`);
    console.error('请通过 --source 指定 shu-logo.svg 的实际路径。');
    process.exit(1);
  }

  if (!existsSync(TAURI_CLI_BIN)) {
    console.error(`❌ 找不到本地 Tauri CLI: ${TAURI_CLI_BIN}`);
    console.error('请先在项目根目录运行 pnpm install 安装依赖。');
    process.exit(1);
  }

  const rawSvg = readFileSync(opts.source, 'utf8');
  const geometry = parseOrbitalGeometry(rawSvg);
  const masterSvg = buildMasterIconSvg(rawSvg, opts.theme);

  console.log('=== 诛冬AI管家品牌图标与安装包视觉资产生成计划 ===');
  console.log(`源 SVG  : ${opts.source}`);
  console.log(`底板风格: ${opts.theme}`);
  console.log(`目标目录: ${opts.out}${opts.apply ? ' (正式覆盖模式)' : ' (安全预览模式)'}`);
  console.log(`Tauri CLI: ${TAURI_CLI_BIN}`);

  if (opts.dryRun) {
    console.log('\n[dry-run] 将执行步骤:');
    console.log(
      `  1. "${process.execPath}" "${TAURI_CLI_BIN}" icon <master-1024x1024.svg> --output "${opts.out}"`,
    );
    console.log(
      '  2. 重建 icon.ico（16/24/32/48/64 为 32-bit 无压缩 DIB BMP + AND Mask；256 为 PNG）',
    );
    console.log('  3. 生成 24-bit 无压缩 NSIS 位图: nsis-header.bmp (150×57), nsis-sidebar.bmp (164×314)');
    console.log(
      '  4. 生成 macOS 纯黑模板托盘图标: tray/macos/{statusTemplate.png,statusTemplate@2x.png,statusbar_template_3x.png}',
    );
    console.log('\n[dry-run] 检查通过，未写入任何文件。');
    return;
  }

  const stageDir = mkdtempSync(join(tmpdir(), 'zhudong-icon-stage-'));
  const masterSvgPath = join(stageDir, 'zhudong-app-icon.svg');

  try {
    writeFileSync(masterSvgPath, masterSvg, 'utf8');
    mkdirSync(opts.out, { recursive: true });

    // 1. 使用 Tauri CLI 生成全平台 PNG / StoreLogo / icon.icns / 初始 icon.ico
    console.log('\n[1/4] 调用 tauri icon 生成全平台应用图标...');
    const hadIosDir = existsSync(join(opts.out, 'ios'));
    const hadAndroidDir = existsSync(join(opts.out, 'android'));
    runTauriIcon([masterSvgPath, '--output', opts.out], false);
    // 清理桌面端不需要的移动端图标子目录（若此前不存在）
    if (!hadIosDir) {
      rmSync(join(opts.out, 'ios'), { recursive: true, force: true });
    }
    if (!hadAndroidDir) {
      rmSync(join(opts.out, 'android'), { recursive: true, force: true });
    }

    // 2. 重建 Windows 原生兼容 icon.ico（16/24/32/48/64 DIB BMP + 256 PNG）
    console.log('\n[2/4] 重建 Windows 兼容 icon.ico（16/24/32/48/64 DIB BMP + 256 PNG）...');
    const icoPath = join(opts.out, 'icon.ico');
    const pngFrames = extractPngFramesFromIco(icoPath);
    const missingSizes = ICO_ALL_SIZES.filter((s) => !pngFrames.has(s));
    if (missingSizes.length > 0) {
      const extraPngs = renderSvgToPngs(
        masterSvg,
        missingSizes,
        join(stageDir, 'ico-frames'),
        'ico-fallback',
      );
      for (const [size, buf] of extraPngs) {
        pngFrames.set(size, buf);
      }
    }
    const rebuiltIco = buildWindowsIco(pngFrames);
    writeFileSync(icoPath, rebuiltIco);
    console.log(`✅ icon.ico 已重建 (${rebuiltIco.length} bytes, 6 帧: 16/24/32/48/64 DIB + 256 PNG)`);

    // 3. 生成 Windows NSIS 安装向导 24-bit BMP 位图
    console.log('\n[3/4] 生成 Windows NSIS 安装向导位图（24-bit 无压缩 BMP）...');
    const headerPng = renderSvgToPngs(
      buildNsisHeaderSvg(geometry),
      [150],
      join(stageDir, 'nsis-header'),
      'nsis-header',
    ).get(150);
    const headerBmp = encodeCroppedRgb24Bmp(decodePngToRgba(headerPng), 150, 57, [0xfa, 0xf8, 0xf4]);
    const headerBmpPath = join(opts.out, 'nsis-header.bmp');
    writeFileSync(headerBmpPath, headerBmp);
    console.log(`✅ nsis-header.bmp 已生成 (150×57, ${headerBmp.length} bytes)`);

    const sidebarPng = renderSvgToPngs(
      buildNsisSidebarSvg(geometry),
      [314],
      join(stageDir, 'nsis-sidebar'),
      'nsis-sidebar',
    ).get(314);
    const sidebarBmp = encodeCroppedRgb24Bmp(
      decodePngToRgba(sidebarPng),
      164,
      314,
      [0x18, 0x14, 0x11],
    );
    const sidebarBmpPath = join(opts.out, 'nsis-sidebar.bmp');
    writeFileSync(sidebarBmpPath, sidebarBmp);
    console.log(`✅ nsis-sidebar.bmp 已生成 (164×314, ${sidebarBmp.length} bytes)`);

    // 4. 生成 macOS 菜单栏纯黑模板托盘图标
    console.log('\n[4/4] 生成 macOS 菜单栏单色模板托盘图标（22/44/66）...');
    const trayStageDir = join(stageDir, 'tray-macos');
    renderSvgToPngs(buildMacOsTrayTemplateSvg(geometry), [22, 44, 66], trayStageDir, 'tray-macos');
    const trayOutDir = join(opts.out, 'tray', 'macos');
    mkdirSync(trayOutDir, { recursive: true });
    copyFileSync(join(trayStageDir, '22x22.png'), join(trayOutDir, 'statusTemplate.png'));
    copyFileSync(join(trayStageDir, '44x44.png'), join(trayOutDir, 'statusTemplate@2x.png'));
    copyFileSync(join(trayStageDir, '66x66.png'), join(trayOutDir, 'statusbar_template_3x.png'));
    console.log(
      '✅ macOS 托盘模板图标已更新: statusTemplate.png (22×22), statusTemplate@2x.png (44×44), statusbar_template_3x.png (66×66)',
    );

    console.log(`\n🎉 全部品牌图标与安装包视觉资产已生成至: ${opts.out}`);
    if (!opts.apply) {
      console.log('ℹ️ 当前为预览目录，未修改正式图标。确认效果满意后，可执行：');
      console.log(`   node scripts/generate-zhudong-icons.mjs --theme ${opts.theme} --apply`);
    }
  } finally {
    rmSync(stageDir, { recursive: true, force: true });
  }
}

try {
  main();
} catch (err) {
  console.error(`\n❌ ${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
}
