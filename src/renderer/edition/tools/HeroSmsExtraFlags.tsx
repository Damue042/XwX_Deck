import * as React from 'react';
import type { ExtraFlagIso } from './heroSmsCatalog';

type ExtraHorizontalIso = 'ye' | 'bo' | 'sl' | 'am' | 'ga' | 'mc' | 'ht' | 'li';
type ExtraVerticalIso = 'ci' | 'td' | 'gn' | 'ml';

const EXTRA_HORIZONTAL_BANDS: Readonly<
  Record<ExtraHorizontalIso, readonly [string, string, string] | readonly [string, string]>
> = {
  ye: ['#CE1126', '#FFFFFF', '#1E1E1E'],
  bo: ['#D52B1E', '#F9E300', '#007934'],
  sl: ['#1EB53A', '#FFFFFF', '#0072C6'],
  am: ['#D90012', '#0033A0', '#F2A800'],
  ga: ['#009E60', '#FCD116', '#3A75C4'],
  mc: ['#CE1126', '#FFFFFF'],
  ht: ['#00209F', '#D21034'],
  li: ['#002B7F', '#CE1126'],
};

const EXTRA_VERTICAL_BANDS: Readonly<Record<ExtraVerticalIso, readonly [string, string, string]>> = {
  ci: ['#F77F00', '#FFFFFF', '#009E60'],
  td: ['#002664', '#FECB00', '#C60C30'],
  gn: ['#CE1126', '#FCD116', '#009460'],
  ml: ['#14B53A', '#FCD116', '#CE1126'],
};

type CustomExtraFlagIso = Exclude<ExtraFlagIso, ExtraHorizontalIso | ExtraVerticalIso>;

function isExtraHorizontal(key: ExtraFlagIso): key is ExtraHorizontalIso {
  return Object.prototype.hasOwnProperty.call(EXTRA_HORIZONTAL_BANDS, key);
}

function isExtraVertical(key: ExtraFlagIso): key is ExtraVerticalIso {
  return Object.prototype.hasOwnProperty.call(EXTRA_VERTICAL_BANDS, key);
}

function UkCanton(): React.ReactElement {
  return (
    <>
      <rect width="7.5" height="6" fill="#012169" />
      <path d="M0 0L7.5 6M7.5 0L0 6" stroke="#FFFFFF" strokeWidth="1.2" />
      <path d="M0 0L7.5 6M7.5 0L0 6" stroke="#C8102E" strokeWidth=".55" />
      <path d="M3.75 0v6M0 3h7.5" stroke="#FFFFFF" strokeWidth="1.8" />
      <path d="M3.75 0v6M0 3h7.5" stroke="#C8102E" strokeWidth=".95" />
    </>
  );
}

function Star5({ cx, cy, r, fill }: { cx: number; cy: number; r: number; fill: string }): React.ReactElement {
  const ir = r * 0.4;
  const pts: string[] = [];
  for (let i = 0; i < 10; i++) {
    const rad = ((i * 36 - 90) * Math.PI) / 180;
    const dist = i % 2 === 0 ? r : ir;
    pts.push(`${(cx + Math.cos(rad) * dist).toFixed(2)},${(cy + Math.sin(rad) * dist).toFixed(2)}`);
  }
  return <polygon points={pts.join(' ')} fill={fill} />;
}

export function renderExtraFlagArtwork(key: ExtraFlagIso): React.ReactElement {
  if (isExtraHorizontal(key)) {
    const bands = EXTRA_HORIZONTAL_BANDS[key];
    if (bands.length === 2) {
      return (
        <>
          <rect width="16" height="6" fill={bands[0]} />
          <rect y="6" width="16" height="6" fill={bands[1]} />
          {key === 'ht' && <rect x="6.2" y="4.3" width="3.6" height="3.4" rx=".4" fill="#FFFFFF" />}
          {key === 'li' && <ellipse cx="4.2" cy="3.2" rx="1.6" ry="1" fill="#FFD83D" />}
        </>
      );
    }
    return (
      <>
        <rect width="16" height="4" fill={bands[0]} />
        <rect y="4" width="16" height="4" fill={bands[1]} />
        <rect y="8" width="16" height="4" fill={bands[2]} />
      </>
    );
  }

  if (isExtraVertical(key)) {
    const [c1, c2, c3] = EXTRA_VERTICAL_BANDS[key];
    return (
      <>
        <rect width="5.34" height="12" fill={c1} />
        <rect x="5.33" width="5.34" height="12" fill={c2} />
        <rect x="10.66" width="5.34" height="12" fill={c3} />
      </>
    );
  }

  const customKey: CustomExtraFlagIso = key;
  switch (customKey) {
    case 'tz':
      return (
        <>
          <rect width="16" height="12" fill="#1EB53A" />
          <polygon points="16,0 16,12 0,12" fill="#00A3DD" />
          <line x1="0" y1="12" x2="16" y2="0" stroke="#FCD116" strokeWidth="4.4" />
          <line x1="0" y1="12" x2="16" y2="0" stroke="#1E1E1E" strokeWidth="2.8" />
        </>
      );
    case 'kg':
      return (
        <>
          <rect width="16" height="12" fill="#E8112D" />
          <circle cx="8" cy="6" r="2.7" fill="#FFEF00" />
          <circle cx="8" cy="6" r="1.7" fill="none" stroke="#E8112D" strokeWidth=".6" />
        </>
      );
    case 'mg':
      return (
        <>
          <rect width="5.5" height="12" fill="#FFFFFF" />
          <rect x="5.5" width="10.5" height="6" fill="#FC3D32" />
          <rect x="5.5" y="6" width="10.5" height="6" fill="#007E3A" />
        </>
      );
    case 'cd':
      return (
        <>
          <rect width="16" height="12" fill="#007FFF" />
          <line x1="0" y1="11.5" x2="16" y2=".5" stroke="#F7D618" strokeWidth="3.6" />
          <line x1="0" y1="11.5" x2="16" y2=".5" stroke="#CE1021" strokeWidth="2.4" />
          <Star5 cx={3.2} cy={3.1} r={1.8} fill="#F7D618" />
        </>
      );
    case 'gm':
      return (
        <>
          <rect width="16" height="4" fill="#CE1126" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="4.7" width="16" height="2.6" fill="#0C1C8C" />
          <rect y="8" width="16" height="4" fill="#3A7728" />
        </>
      );
    case 'gh':
      return (
        <>
          <rect width="16" height="4" fill="#CE1126" />
          <rect y="4" width="16" height="4" fill="#FCD116" />
          <rect y="8" width="16" height="4" fill="#006B3F" />
          <Star5 cx={8} cy={6} r={1.6} fill="#1E1E1E" />
        </>
      );
    case 'cm':
      return (
        <>
          <rect width="5.34" height="12" fill="#007A5E" />
          <rect x="5.33" width="5.34" height="12" fill="#CE1126" />
          <rect x="10.66" width="5.34" height="12" fill="#FCD116" />
          <Star5 cx={8} cy={6} r={1.6} fill="#FCD116" />
        </>
      );
    case 'iq':
      return (
        <>
          <rect width="16" height="4" fill="#CE1126" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#1E1E1E" />
          <rect x="4.8" y="5.4" width="6.4" height="1.2" rx=".5" fill="#007A3D" />
        </>
      );
    case 'ir':
      return (
        <>
          <rect width="16" height="4" fill="#239F40" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#DA0000" />
          <circle cx="8" cy="6" r="1.25" fill="#DA0000" />
        </>
      );
    case 'dz':
      return (
        <>
          <rect width="8" height="12" fill="#006233" />
          <rect x="8" width="8" height="12" fill="#FFFFFF" />
          <circle cx="8" cy="6" r="2.7" fill="#D21034" />
          <circle cx="8.9" cy="6" r="2.1" fill="#FFFFFF" />
          <Star5 cx={9.5} cy={6} r={1.1} fill="#D21034" />
        </>
      );
    case 'sn':
      return (
        <>
          <rect width="5.34" height="12" fill="#00853F" />
          <rect x="5.33" width="5.34" height="12" fill="#FDEF42" />
          <rect x="10.66" width="5.34" height="12" fill="#E31B23" />
          <Star5 cx={8} cy={6} r={1.6} fill="#00853F" />
        </>
      );
    case 've':
      return (
        <>
          <rect width="16" height="4" fill="#CF142B" />
          <rect width="16" height="4" fill="#FFCC00" />
          <rect y="4" width="16" height="4" fill="#00247D" />
          <rect y="8" width="16" height="4" fill="#CF142B" />
          <path d="M5 7a3.2 2.2 0 0 1 6 0" fill="none" stroke="#FFFFFF" strokeWidth=".85" strokeDasharray=".8 .7" />
        </>
      );
    case 'et':
      return (
        <>
          <rect width="16" height="4" fill="#078930" />
          <rect y="4" width="16" height="4" fill="#FCDD09" />
          <rect y="8" width="16" height="4" fill="#DA121A" />
          <circle cx="8" cy="6" r="2.4" fill="#0F47AF" />
          <Star5 cx={8} cy={6} r={1.5} fill="#FCDD09" />
        </>
      );
    case 'mn':
      return (
        <>
          <rect width="5.34" height="12" fill="#DA2032" />
          <rect x="5.33" width="5.34" height="12" fill="#0066B3" />
          <rect x="10.66" width="5.34" height="12" fill="#DA2032" />
          <rect x="2.1" y="3.3" width="1.2" height="5.4" rx=".5" fill="#FFD900" />
        </>
      );
    case 'af':
      return (
        <>
          <rect width="5.34" height="12" fill="#1E1E1E" />
          <rect x="5.33" width="5.34" height="12" fill="#BF0000" />
          <rect x="10.66" width="5.34" height="12" fill="#007A36" />
          <circle cx="8" cy="6" r="1.4" fill="none" stroke="#FFFFFF" strokeWidth=".75" />
        </>
      );
    case 'ug':
      return (
        <>
          <rect width="16" height="2" fill="#1E1E1E" />
          <rect y="2" width="16" height="2" fill="#FCDC04" />
          <rect y="4" width="16" height="2" fill="#D90000" />
          <rect y="6" width="16" height="2" fill="#1E1E1E" />
          <rect y="8" width="16" height="2" fill="#FCDC04" />
          <rect y="10" width="16" height="2" fill="#D90000" />
          <circle cx="8" cy="6" r="2.1" fill="#FFFFFF" />
          <circle cx="8" cy="6" r=".85" fill="#D90000" />
        </>
      );
    case 'ao':
      return (
        <>
          <rect width="16" height="6" fill="#CC092F" />
          <rect y="6" width="16" height="6" fill="#1E1E1E" />
          <path d="M6.4 4.2a2.5 2.5 0 1 1 0 3.6" fill="none" stroke="#FFCB00" strokeWidth="1" />
          <Star5 cx={8.2} cy={5.7} r={1.1} fill="#FFCB00" />
        </>
      );
    case 'pg':
      return (
        <>
          <rect width="16" height="12" fill="#CE1126" />
          <polygon points="0,0 16,12 0,12" fill="#1E1E1E" />
          <circle cx="3.8" cy="7.5" r=".55" fill="#FFFFFF" />
          <circle cx="5.2" cy="9" r=".55" fill="#FFFFFF" />
          <circle cx="3.8" cy="10.2" r=".55" fill="#FFFFFF" />
          <circle cx="2.5" cy="9" r=".55" fill="#FFFFFF" />
          <polygon points="10.2,3.4 13.8,2.2 12.6,5.8 11.2,4.4" fill="#FCD116" />
        </>
      );
    case 'mz':
      return (
        <>
          <rect width="16" height="3.6" fill="#007168" />
          <rect y="3.6" width="16" height="4.8" fill="#FFFFFF" />
          <rect y="4.3" width="16" height="3.4" fill="#1E1E1E" />
          <rect y="8.4" width="16" height="3.6" fill="#FCE100" />
          <polygon points="0,0 6.8,6 0,12" fill="#D21034" />
          <Star5 cx={2.4} cy={6} r={1.45} fill="#FCE100" />
        </>
      );
    case 'py':
      return (
        <>
          <rect width="16" height="4" fill="#D52B1E" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#0038A8" />
          <circle cx="8" cy="6" r="1.2" fill="#FCD116" />
        </>
      );
    case 'hn':
      return (
        <>
          <rect width="16" height="4" fill="#00BCE4" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#00BCE4" />
          <circle cx="8" cy="6" r=".55" fill="#00BCE4" />
          <circle cx="6.2" cy="5.2" r=".45" fill="#00BCE4" />
          <circle cx="9.8" cy="5.2" r=".45" fill="#00BCE4" />
          <circle cx="6.2" cy="6.8" r=".45" fill="#00BCE4" />
          <circle cx="9.8" cy="6.8" r=".45" fill="#00BCE4" />
        </>
      );
    case 'tn':
      return (
        <>
          <rect width="16" height="12" fill="#E70013" />
          <circle cx="8" cy="6" r="3" fill="#FFFFFF" />
          <circle cx="8.2" cy="6" r="1.9" fill="#E70013" />
          <circle cx="8.9" cy="6" r="1.45" fill="#FFFFFF" />
          <Star5 cx={9.1} cy={6} r={.9} fill="#E70013" />
        </>
      );
    case 'ni':
      return (
        <>
          <rect width="16" height="4" fill="#0067C6" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#0067C6" />
          <polygon points="8,4.6 9.3,7.1 6.7,7.1" fill="#F2C811" />
        </>
      );
    case 'tl':
      return (
        <>
          <rect width="16" height="12" fill="#DC241F" />
          <polygon points="0,0 8.2,6 0,12" fill="#FFC726" />
          <polygon points="0,0 5.6,6 0,12" fill="#1E1E1E" />
          <Star5 cx={2.1} cy={6} r={1.3} fill="#FFFFFF" />
        </>
      );
    case 'cr':
      return (
        <>
          <rect width="16" height="2" fill="#002B7F" />
          <rect y="2" width="16" height="2" fill="#FFFFFF" />
          <rect y="4" width="16" height="4" fill="#CE1126" />
          <rect y="8" width="16" height="2" fill="#FFFFFF" />
          <rect y="10" width="16" height="2" fill="#002B7F" />
        </>
      );
    case 'gt':
      return (
        <>
          <rect width="5.34" height="12" fill="#4997D0" />
          <rect x="5.33" width="5.34" height="12" fill="#FFFFFF" />
          <rect x="10.66" width="5.34" height="12" fill="#4997D0" />
          <circle cx="8" cy="6" r="1.25" fill="#6AA84F" />
        </>
      );
    case 'zw':
      return (
        <>
          <rect width="16" height="1.72" fill="#006400" />
          <rect y="1.72" width="16" height="1.72" fill="#FFD200" />
          <rect y="3.44" width="16" height="1.72" fill="#D40000" />
          <rect y="5.16" width="16" height="1.68" fill="#1E1E1E" />
          <rect y="6.84" width="16" height="1.72" fill="#D40000" />
          <rect y="8.56" width="16" height="1.72" fill="#FFD200" />
          <rect y="10.28" width="16" height="1.72" fill="#006400" />
          <polygon points="0,0 6.5,6 0,12" fill="#FFFFFF" stroke="#1E1E1E" strokeWidth=".5" />
          <Star5 cx={2.2} cy={6} r={1.35} fill="#D40000" />
        </>
      );
    case 'pr':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <rect width="16" height="2.4" fill="#ED0000" />
          <rect y="4.8" width="16" height="2.4" fill="#ED0000" />
          <rect y="9.6" width="16" height="2.4" fill="#ED0000" />
          <polygon points="0,0 7,6 0,12" fill="#0050F0" />
          <Star5 cx={2.5} cy={6} r={1.45} fill="#FFFFFF" />
        </>
      );
    case 'sd':
      return (
        <>
          <rect width="16" height="4" fill="#D21034" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#1E1E1E" />
          <polygon points="0,0 6.2,6 0,12" fill="#007229" />
        </>
      );
    case 'tg':
      return (
        <>
          <rect width="16" height="2.4" fill="#006A4E" />
          <rect y="2.4" width="16" height="2.4" fill="#FFCE00" />
          <rect y="4.8" width="16" height="2.4" fill="#006A4E" />
          <rect y="7.2" width="16" height="2.4" fill="#FFCE00" />
          <rect y="9.6" width="16" height="2.4" fill="#006A4E" />
          <rect width="6.5" height="7.2" fill="#D21034" />
          <Star5 cx={3.25} cy={3.6} r={1.65} fill="#FFFFFF" />
        </>
      );
    case 'sv':
      return (
        <>
          <rect width="16" height="4" fill="#0F47AF" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#0F47AF" />
          <circle cx="8" cy="6" r="1.2" fill="#E5B80B" />
        </>
      );
    case 'ly':
      return (
        <>
          <rect width="16" height="3" fill="#E70013" />
          <rect y="3" width="16" height="6" fill="#1E1E1E" />
          <rect y="9" width="16" height="3" fill="#239E46" />
          <circle cx="7.6" cy="6" r="1.65" fill="#FFFFFF" />
          <circle cx="8.2" cy="6" r="1.3" fill="#1E1E1E" />
          <Star5 cx={9.4} cy={6} r={.75} fill="#FFFFFF" />
        </>
      );
    case 'jm':
      return (
        <>
          <rect width="16" height="12" fill="#009B3A" />
          <polygon points="0,0 6.2,6 0,12" fill="#1E1E1E" />
          <polygon points="16,0 9.8,6 16,12" fill="#1E1E1E" />
          <path d="M0 0L16 12M16 0L0 12" stroke="#FED100" strokeWidth="2.1" />
        </>
      );
    case 'tt':
      return (
        <>
          <rect width="16" height="12" fill="#CE1126" />
          <line x1="2.2" y1="0" x2="13.8" y2="12" stroke="#FFFFFF" strokeWidth="3.6" />
          <line x1="2.2" y1="0" x2="13.8" y2="12" stroke="#1E1E1E" strokeWidth="2.3" />
        </>
      );
    case 'ec':
      return (
        <>
          <rect width="16" height="6" fill="#FFD100" />
          <rect y="6" width="16" height="3" fill="#0038A8" />
          <rect y="9" width="16" height="3" fill="#CE1126" />
          <ellipse cx="8" cy="6" rx="1.4" ry="1.8" fill="#8B5A2B" />
        </>
      );
    case 'sz':
      return (
        <>
          <rect width="16" height="2.4" fill="#3E5EB9" />
          <rect y="2.4" width="16" height="7.2" fill="#FFD900" />
          <rect y="3.1" width="16" height="5.8" fill="#B10C0C" />
          <rect y="9.6" width="16" height="2.4" fill="#3E5EB9" />
          <ellipse cx="8" cy="6" rx="2.6" ry="1.5" fill="#1E1E1E" />
          <path d="M8 4.5a2.6 1.5 0 0 1 0 3z" fill="#FFFFFF" />
        </>
      );
    case 'om':
      return (
        <>
          <rect width="16" height="4" fill="#FFFFFF" />
          <rect y="4" width="16" height="4" fill="#DB161B" />
          <rect y="8" width="16" height="4" fill="#008000" />
          <rect width="4.8" height="12" fill="#DB161B" />
          <circle cx="2.4" cy="2.6" r=".85" fill="#FFFFFF" />
        </>
      );
    case 'ba':
      return (
        <>
          <rect width="16" height="12" fill="#002395" />
          <polygon points="4.5,0 12.8,0 12.8,10.5" fill="#FECB00" />
          <circle cx="4.3" cy="1.8" r=".55" fill="#FFFFFF" />
          <circle cx="6.2" cy="4.2" r=".55" fill="#FFFFFF" />
          <circle cx="8.1" cy="6.6" r=".55" fill="#FFFFFF" />
          <circle cx="10" cy="9" r=".55" fill="#FFFFFF" />
        </>
      );
    case 'do':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <rect width="6.8" height="4.8" fill="#002D62" />
          <rect x="9.2" width="6.8" height="4.8" fill="#CE1126" />
          <rect y="7.2" width="6.8" height="4.8" fill="#CE1126" />
          <rect x="9.2" y="7.2" width="6.8" height="4.8" fill="#002D62" />
          <circle cx="8" cy="6" r=".95" fill="#007A3D" />
        </>
      );
    case 'sy':
      return (
        <>
          <rect width="16" height="4" fill="#007A3D" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#1E1E1E" />
          <Star5 cx={5} cy={6} r={1} fill="#CE1126" />
          <Star5 cx={8} cy={6} r={1} fill="#CE1126" />
          <Star5 cx={11} cy={6} r={1} fill="#CE1126" />
        </>
      );
    case 'pa':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <rect x="8" width="8" height="6" fill="#DA121A" />
          <rect y="6" width="8" height="6" fill="#072357" />
          <Star5 cx={4} cy={3} r={1.4} fill="#072357" />
          <Star5 cx={12} cy={9} r={1.4} fill="#DA121A" />
        </>
      );
    case 'cu':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <rect width="16" height="2.4" fill="#002A8F" />
          <rect y="4.8" width="16" height="2.4" fill="#002A8F" />
          <rect y="9.6" width="16" height="2.4" fill="#002A8F" />
          <polygon points="0,0 7,6 0,12" fill="#CF142B" />
          <Star5 cx={2.5} cy={6} r={1.45} fill="#FFFFFF" />
        </>
      );
    case 'mr':
      return (
        <>
          <rect width="16" height="12" fill="#D01C1F" />
          <rect y="2" width="16" height="8" fill="#00A95C" />
          <circle cx="8" cy="6.2" r="2.3" fill="#FFD700" />
          <circle cx="8" cy="5.4" r="2.1" fill="#00A95C" />
          <Star5 cx={8} cy={4.9} r={.95} fill="#FFD700" />
        </>
      );
    case 'jo':
      return (
        <>
          <rect width="16" height="4" fill="#1E1E1E" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#007A3D" />
          <polygon points="0,0 6.8,6 0,12" fill="#CE1126" />
          <Star5 cx={2.4} cy={6} r={1.15} fill="#FFFFFF" />
        </>
      );
    case 'bb':
      return (
        <>
          <rect width="5.34" height="12" fill="#00267F" />
          <rect x="5.33" width="5.34" height="12" fill="#FFC726" />
          <rect x="10.66" width="5.34" height="12" fill="#00267F" />
          <path d="M8 3.6v4.6M6.6 4.4l.4 2.2h2l.4-2.2" fill="none" stroke="#1E1E1E" strokeWidth=".9" />
        </>
      );
    case 'bi':
      return (
        <>
          <rect width="16" height="12" fill="#CE1126" />
          <polygon points="0,0 7.2,6 0,12" fill="#1EB53A" />
          <polygon points="16,0 8.8,6 16,12" fill="#1EB53A" />
          <path d="M0 0L16 12M16 0L0 12" stroke="#FFFFFF" strokeWidth="1.9" />
          <circle cx="8" cy="6" r="2.5" fill="#FFFFFF" />
          <circle cx="8" cy="4.9" r=".55" fill="#CE1126" />
          <circle cx="7" cy="6.6" r=".55" fill="#CE1126" />
          <circle cx="9" cy="6.6" r=".55" fill="#CE1126" />
        </>
      );
    case 'bj':
      return (
        <>
          <rect width="6" height="12" fill="#008751" />
          <rect x="6" width="10" height="6" fill="#FCD116" />
          <rect x="6" y="6" width="10" height="6" fill="#E8112D" />
        </>
      );
    case 'bn':
      return (
        <>
          <rect width="16" height="12" fill="#F7E017" />
          <line x1="0" y1="2.2" x2="16" y2="8.4" stroke="#FFFFFF" strokeWidth="2.3" />
          <line x1="0" y1="4.1" x2="16" y2="10.3" stroke="#1E1E1E" strokeWidth="2.1" />
          <circle cx="8" cy="6" r="1.5" fill="#CF1126" />
        </>
      );
    case 'bs':
      return (
        <>
          <rect width="16" height="4" fill="#00778B" />
          <rect y="4" width="16" height="4" fill="#FFC72C" />
          <rect y="8" width="16" height="4" fill="#00778B" />
          <polygon points="0,0 6.5,6 0,12" fill="#1E1E1E" />
        </>
      );
    case 'bw':
      return (
        <>
          <rect width="16" height="12" fill="#6DA9D2" />
          <rect y="4.2" width="16" height="3.6" fill="#FFFFFF" />
          <rect y="4.9" width="16" height="2.2" fill="#1E1E1E" />
        </>
      );
    case 'bz':
      return (
        <>
          <rect width="16" height="12" fill="#D90F19" />
          <rect y="1.6" width="16" height="8.8" fill="#171696" />
          <circle cx="8" cy="6" r="2.7" fill="#FFFFFF" />
          <circle cx="8" cy="6" r="1.6" fill="none" stroke="#338A3E" strokeWidth=".85" />
        </>
      );
    case 'cf':
      return (
        <>
          <rect width="16" height="3" fill="#003082" />
          <rect y="3" width="16" height="3" fill="#FFFFFF" />
          <rect y="6" width="16" height="3" fill="#289728" />
          <rect y="9" width="16" height="3" fill="#FFCE00" />
          <rect x="6.5" width="3" height="12" fill="#D21034" />
          <Star5 cx={2.4} cy={1.5} r={1.05} fill="#FFCE00" />
        </>
      );
    case 'dm':
      return (
        <>
          <rect width="16" height="12" fill="#006B3F" />
          <rect x="6.5" width="3" height="12" fill="#FCD116" />
          <rect y="4.5" width="16" height="3" fill="#FCD116" />
          <rect x="7.3" width="1.4" height="12" fill="#1E1E1E" />
          <rect y="5.3" width="16" height="1.4" fill="#1E1E1E" />
          <circle cx="8" cy="6" r="2.3" fill="#D41C30" />
          <circle cx="8" cy="6" r=".85" fill="#9461C9" />
        </>
      );
    case 'gd':
      return (
        <>
          <rect width="16" height="12" fill="#CE1126" />
          <rect x="1.5" y="1.4" width="13" height="9.2" fill="#007A5E" />
          <polygon points="1.5,1.4 14.5,1.4 8,6" fill="#FCD116" />
          <polygon points="1.5,10.6 14.5,10.6 8,6" fill="#FCD116" />
          <circle cx="8" cy="6" r="1.8" fill="#CE1126" />
          <Star5 cx={8} cy={6} r={1.1} fill="#FCD116" />
        </>
      );
    case 'gw':
      return (
        <>
          <rect width="5.5" height="12" fill="#CE1126" />
          <rect x="5.5" width="10.5" height="6" fill="#FCD116" />
          <rect x="5.5" y="6" width="10.5" height="6" fill="#009E49" />
          <Star5 cx={2.75} cy={6} r={1.5} fill="#1E1E1E" />
        </>
      );
    case 'gy':
      return (
        <>
          <rect width="16" height="12" fill="#009E49" />
          <polygon points="0,0 15.2,6 0,12" fill="#FFFFFF" />
          <polygon points="0,.8 13.6,6 0,11.2" fill="#FCD116" />
          <polygon points="0,0 7.6,6 0,12" fill="#1E1E1E" />
          <polygon points="0,1 6.3,6 0,11" fill="#CE1126" />
        </>
      );
    case 'km':
      return (
        <>
          <rect width="16" height="3" fill="#FFC61E" />
          <rect y="3" width="16" height="3" fill="#FFFFFF" />
          <rect y="6" width="16" height="3" fill="#CE1126" />
          <rect y="9" width="16" height="3" fill="#3A75C4" />
          <polygon points="0,0 7.2,6 0,12" fill="#3D8E33" />
          <circle cx="2.5" cy="6" r="1.45" fill="#FFFFFF" />
          <circle cx="3.1" cy="6" r="1.2" fill="#3D8E33" />
        </>
      );
    case 'kn':
      return (
        <>
          <rect width="16" height="12" fill="#009E49" />
          <polygon points="16,0 16,12 0,12" fill="#CE1126" />
          <line x1="0" y1="12" x2="16" y2="0" stroke="#FCD116" strokeWidth="4.4" />
          <line x1="0" y1="12" x2="16" y2="0" stroke="#1E1E1E" strokeWidth="3" />
          <Star5 cx={5.4} cy={8} r={1.15} fill="#FFFFFF" />
          <Star5 cx={10.6} cy={4} r={1.15} fill="#FFFFFF" />
        </>
      );
    case 'lr':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <rect width="16" height="1.5" fill="#BF0A30" />
          <rect y="3" width="16" height="1.5" fill="#BF0A30" />
          <rect y="6" width="16" height="1.5" fill="#BF0A30" />
          <rect y="9" width="16" height="1.5" fill="#BF0A30" />
          <rect y="11" width="16" height="1" fill="#BF0A30" />
          <rect width="6" height="6" fill="#002868" />
          <Star5 cx={3} cy={3} r={1.6} fill="#FFFFFF" />
        </>
      );
    case 'ls':
      return (
        <>
          <rect width="16" height="3.8" fill="#00209F" />
          <rect y="3.8" width="16" height="4.4" fill="#FFFFFF" />
          <rect y="8.2" width="16" height="3.8" fill="#009543" />
          <polygon points="8,4.4 9.5,7.4 6.5,7.4" fill="#1E1E1E" />
        </>
      );
    case 'mw':
      return (
        <>
          <rect width="16" height="4" fill="#1E1E1E" />
          <path d="M5.4 4a2.6 2.2 0 0 1 5.2 0z" fill="#CE1126" />
          <rect y="4" width="16" height="4" fill="#CE1126" />
          <rect y="8" width="16" height="4" fill="#339E35" />
        </>
      );
    case 'na':
      return (
        <>
          <rect width="16" height="12" fill="#003580" />
          <polygon points="16,0 16,12 0,12" fill="#009543" />
          <line x1="0" y1="12" x2="16" y2="0" stroke="#FFFFFF" strokeWidth="4.2" />
          <line x1="0" y1="12" x2="16" y2="0" stroke="#D21034" strokeWidth="2.8" />
          <circle cx="3.3" cy="3.1" r="1.5" fill="#FFCE00" />
        </>
      );
    case 'ne':
      return (
        <>
          <rect width="16" height="4" fill="#E05206" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#0DB02B" />
          <circle cx="8" cy="6" r="1.4" fill="#E05206" />
        </>
      );
    case 'rw':
      return (
        <>
          <rect width="16" height="6" fill="#00A1DE" />
          <rect y="6" width="16" height="3" fill="#FAD201" />
          <rect y="9" width="16" height="3" fill="#20603D" />
          <circle cx="12.6" cy="3" r="1.35" fill="#E5BE01" />
        </>
      );
    case 'sr':
      return (
        <>
          <rect width="16" height="2.4" fill="#377E3F" />
          <rect y="2.4" width="16" height="7.2" fill="#FFFFFF" />
          <rect y="3.4" width="16" height="5.2" fill="#B40A2D" />
          <rect y="9.6" width="16" height="2.4" fill="#377E3F" />
          <Star5 cx={8} cy={6} r={1.85} fill="#ECC81D" />
        </>
      );
    case 'tj':
      return (
        <>
          <rect width="16" height="3.6" fill="#CC0000" />
          <rect y="3.6" width="16" height="4.8" fill="#FFFFFF" />
          <rect y="8.4" width="16" height="3.6" fill="#006600" />
          <path d="M6.4 6.6h3.2M7 5.5h2" stroke="#F8C300" strokeWidth=".9" strokeLinecap="round" />
        </>
      );
    case 'bh':
      return (
        <>
          <rect width="16" height="12" fill="#CE1126" />
          <polygon points="0,0 4.6,0 6.2,1.2 4.6,2.4 6.2,3.6 4.6,4.8 6.2,6 4.6,7.2 6.2,8.4 4.6,9.6 6.2,10.8 4.6,12 0,12" fill="#FFFFFF" />
        </>
      );
    case 'zm':
      return (
        <>
          <rect width="16" height="12" fill="#198A00" />
          <rect x="10.6" y="4.5" width="1.8" height="7.5" fill="#DE2010" />
          <rect x="12.4" y="4.5" width="1.8" height="7.5" fill="#1E1E1E" />
          <rect x="14.2" y="4.5" width="1.8" height="7.5" fill="#EF7D00" />
          <path d="M11 3.1h4.4" stroke="#EF7D00" strokeWidth="1.2" strokeLinecap="round" />
        </>
      );
    case 'so':
      return (
        <>
          <rect width="16" height="12" fill="#4189DD" />
          <Star5 cx={8} cy={6} r={2.5} fill="#FFFFFF" />
        </>
      );
    case 'cg':
      return (
        <>
          <rect width="16" height="12" fill="#009543" />
          <polygon points="16,0 16,12 4,12" fill="#DC241F" />
          <polygon points="11.5,0 16,0 4.5,12 0,12" fill="#FBDE4A" />
        </>
      );
    case 'bf':
      return (
        <>
          <rect width="16" height="6" fill="#EF2B2D" />
          <rect y="6" width="16" height="6" fill="#009E49" />
          <Star5 cx={8} cy={6} r={1.8} fill="#FCD116" />
        </>
      );
    case 'lb':
      return (
        <>
          <rect width="16" height="3" fill="#EE161F" />
          <rect y="3" width="16" height="6" fill="#FFFFFF" />
          <rect y="9" width="16" height="3" fill="#EE161F" />
          <polygon points="8,3.6 10.1,7.6 5.9,7.6" fill="#00A651" />
          <rect x="7.5" y="7.5" width="1" height="1.1" fill="#00A651" />
        </>
      );
    case 'al':
      return (
        <>
          <rect width="16" height="12" fill="#E41E20" />
          <path d="M8 3.6L6 5.6l1.1 1.6L6.4 8.5 8 7.6l1.6.9-.7-1.3L10 5.6z" fill="#1E1E1E" />
        </>
      );
    case 'uy':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <rect y="1.5" width="16" height="1.35" fill="#0038A8" />
          <rect y="4.2" width="16" height="1.35" fill="#0038A8" />
          <rect y="6.9" width="16" height="1.35" fill="#0038A8" />
          <rect y="9.6" width="16" height="1.35" fill="#0038A8" />
          <rect width="6.2" height="6.2" fill="#FFFFFF" />
          <circle cx="3.1" cy="3.1" r="1.55" fill="#FCD116" />
        </>
      );
    case 'mu':
      return (
        <>
          <rect width="16" height="3" fill="#EA2839" />
          <rect y="3" width="16" height="3" fill="#1A206D" />
          <rect y="6" width="16" height="3" fill="#FFD500" />
          <rect y="9" width="16" height="3" fill="#00A551" />
        </>
      );
    case 'bt':
      return (
        <>
          <rect width="16" height="12" fill="#FFD520" />
          <polygon points="16,0 16,12 0,12" fill="#FF4E12" />
          <path d="M4.8 8.6L11.2 3.4" stroke="#FFFFFF" strokeWidth="1.9" strokeLinecap="round" />
        </>
      );
    case 'mv':
      return (
        <>
          <rect width="16" height="12" fill="#D21034" />
          <rect x="2.6" y="2.2" width="10.8" height="7.6" fill="#007E3A" />
          <circle cx="8.4" cy="6" r="2.2" fill="#FFFFFF" />
          <circle cx="9.2" cy="6" r="1.8" fill="#007E3A" />
        </>
      );
    case 'tm':
      return (
        <>
          <rect width="16" height="12" fill="#28AE66" />
          <rect x="2.4" width="2.4" height="12" fill="#D22630" />
          <circle cx="7.8" cy="4.2" r="1.5" fill="#FFFFFF" />
          <circle cx="7.3" cy="3.8" r="1.35" fill="#28AE66" />
        </>
      );
    case 'lc':
      return (
        <>
          <rect width="16" height="12" fill="#66CCFF" />
          <polygon points="8,1.8 11.8,10.2 4.2,10.2" fill="#FFFFFF" />
          <polygon points="8,2.9 11,10.2 5,10.2" fill="#1E1E1E" />
          <polygon points="8,6.2 11.8,10.2 4.2,10.2" fill="#FCD116" />
        </>
      );
    case 'vc':
      return (
        <>
          <rect width="4.2" height="12" fill="#0072C6" />
          <rect x="4.2" width="7.6" height="12" fill="#FCD116" />
          <rect x="11.8" width="4.2" height="12" fill="#009E60" />
          <polygon points="6.6,5 7.4,6 6.6,7 5.8,6" fill="#009E60" />
          <polygon points="9.4,5 10.2,6 9.4,7 8.6,6" fill="#009E60" />
          <polygon points="8,6.8 8.8,7.8 8,8.8 7.2,7.8" fill="#009E60" />
        </>
      );
    case 'gq':
      return (
        <>
          <rect width="16" height="4" fill="#3E9A00" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#E32118" />
          <polygon points="0,0 4.5,6 0,12" fill="#0073CE" />
          <circle cx="8.6" cy="6" r="1" fill="#8C6239" />
        </>
      );
    case 'dj':
      return (
        <>
          <rect width="16" height="6" fill="#6AB2E7" />
          <rect y="6" width="16" height="6" fill="#12AD2B" />
          <polygon points="0,0 7.2,6 0,12" fill="#FFFFFF" />
          <Star5 cx={2.5} cy={6} r={1.45} fill="#D7141A" />
        </>
      );
    case 'ag':
      return (
        <>
          <rect width="16" height="12" fill="#CE1126" />
          <polygon points="0,0 16,0 8,12" fill="#1E1E1E" />
          <circle cx="8" cy="5.2" r="2" fill="#FCD116" />
          <polygon points="3.3,5 12.7,5 8,12" fill="#0072C6" />
          <polygon points="5,7.6 11,7.6 8,12" fill="#FFFFFF" />
        </>
      );
    case 'ky':
      return (
        <>
          <rect width="16" height="12" fill="#012169" />
          <UkCanton />
          <rect x="10.4" y="4.5" width="3" height="3.6" rx=".7" fill="#CE1126" stroke="#FCD116" strokeWidth=".55" />
        </>
      );
    case 'me':
      return (
        <>
          <rect width="16" height="12" fill="#D4AF37" />
          <rect x="1" y="1" width="14" height="10" fill="#C40308" />
          <circle cx="8" cy="6" r="1.9" fill="#D4AF37" />
        </>
      );
    case 'er':
      return (
        <>
          <rect width="16" height="6" fill="#12AD2B" />
          <rect y="6" width="16" height="6" fill="#4189DD" />
          <polygon points="0,0 16,6 0,12" fill="#EA0437" />
          <circle cx="3.6" cy="6" r="1.6" fill="none" stroke="#FFC726" strokeWidth=".85" />
        </>
      );
    case 'ss':
      return (
        <>
          <rect width="16" height="3.6" fill="#1E1E1E" />
          <rect y="3.6" width="16" height="4.8" fill="#FFFFFF" />
          <rect y="4.3" width="16" height="3.4" fill="#DA121A" />
          <rect y="8.4" width="16" height="3.6" fill="#078930" />
          <polygon points="0,0 6.8,6 0,12" fill="#0F47AF" />
          <Star5 cx={2.4} cy={6} r={1.35} fill="#FCDD09" />
        </>
      );
    case 'st':
      return (
        <>
          <rect width="16" height="3.4" fill="#12AD2B" />
          <rect y="3.4" width="16" height="5.2" fill="#FFCE00" />
          <rect y="8.6" width="16" height="3.4" fill="#12AD2B" />
          <polygon points="0,0 5.5,6 0,12" fill="#D21034" />
          <Star5 cx={8.2} cy={6} r={1.25} fill="#1E1E1E" />
          <Star5 cx={12.4} cy={6} r={1.25} fill="#1E1E1E" />
        </>
      );
    case 'aw':
      return (
        <>
          <rect width="16" height="12" fill="#4189DD" />
          <rect y="7.8" width="16" height=".85" fill="#F9D616" />
          <rect y="9.4" width="16" height=".85" fill="#F9D616" />
          <polygon points="3.2,1.6 3.9,3 5.3,3.7 3.9,4.4 3.2,5.8 2.5,4.4 1.1,3.7 2.5,3" fill="#D21034" stroke="#FFFFFF" strokeWidth=".4" />
        </>
      );
    case 'ms':
      return (
        <>
          <rect width="16" height="12" fill="#012169" />
          <UkCanton />
          <rect x="10.6" y="4.5" width="2.8" height="3.5" rx=".7" fill="#0097C9" stroke="#FCD116" strokeWidth=".45" />
        </>
      );
    case 'ai':
      return (
        <>
          <rect width="16" height="12" fill="#012169" />
          <UkCanton />
          <rect x="10.6" y="4.5" width="2.8" height="3.5" rx=".7" fill="#FFFFFF" />
          <rect x="10.6" y="6.8" width="2.8" height="1.2" fill="#74ACDF" />
        </>
      );
    case 'mk':
      return (
        <>
          <rect width="16" height="12" fill="#D20000" />
          <path d="M0 0L16 12M16 0L0 12M8 0v12M0 6h16" stroke="#FFE600" strokeWidth="1.35" />
          <circle cx="8" cy="6" r="2.2" fill="#FFE600" stroke="#D20000" strokeWidth=".5" />
        </>
      );
    case 'sc':
      return (
        <>
          <rect width="16" height="12" fill="#003D88" />
          <polygon points="0,12 5.4,0 11,0" fill="#FCD856" />
          <polygon points="0,12 11,0 16,0 16,4.2" fill="#D62828" />
          <polygon points="0,12 16,4.2 16,8.2" fill="#FFFFFF" />
          <polygon points="0,12 16,8.2 16,12" fill="#007A3D" />
        </>
      );
    case 'nc':
      return (
        <>
          <rect width="16" height="4" fill="#0035AD" />
          <rect y="4" width="16" height="4" fill="#ED4135" />
          <rect y="8" width="16" height="4" fill="#009543" />
          <circle cx="5.6" cy="6" r="2.6" fill="#FAE600" stroke="#1E1E1E" strokeWidth=".55" />
        </>
      );
    case 'cv':
      return (
        <>
          <rect width="16" height="12" fill="#003893" />
          <rect y="6.5" width="16" height="2.4" fill="#FFFFFF" />
          <rect y="7.2" width="16" height="1" fill="#CF2027" />
          <circle cx="6" cy="7.7" r="2.2" fill="none" stroke="#F7D116" strokeWidth=".7" strokeDasharray=".75 .75" />
        </>
      );
    case 'ps':
      return (
        <>
          <rect width="16" height="4" fill="#1E1E1E" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#007A3D" />
          <polygon points="0,0 6.2,6 0,12" fill="#CE1126" />
        </>
      );
    case 'fj':
      return (
        <>
          <rect width="16" height="12" fill="#68BFE5" />
          <UkCanton />
          <rect x="10.4" y="4.2" width="3" height="3.8" rx=".6" fill="#FFFFFF" stroke="#CE1126" strokeWidth=".55" />
          <path d="M11.9 4.2v3.8M10.4 6.1h3" stroke="#CE1126" strokeWidth=".65" />
        </>
      );
    case 'ws':
      return (
        <>
          <rect width="16" height="12" fill="#CE1126" />
          <rect width="8" height="6" fill="#002B7F" />
          <circle cx="4" cy="1.7" r=".55" fill="#FFFFFF" />
          <circle cx="4" cy="4.4" r=".6" fill="#FFFFFF" />
          <circle cx="2.5" cy="3" r=".5" fill="#FFFFFF" />
          <circle cx="5.5" cy="3" r=".5" fill="#FFFFFF" />
        </>
      );
    case 'mt':
      return (
        <>
          <rect width="8" height="12" fill="#FFFFFF" />
          <rect x="8" width="8" height="12" fill="#CF142B" />
          <path d="M2.6 1.5v2.2M1.5 2.6h2.2" stroke="#A6A6A6" strokeWidth=".95" />
        </>
      );
    case 'gi':
      return (
        <>
          <rect width="16" height="8" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#DA000C" />
          <rect x="5.4" y="3.2" width="5.2" height="4.8" fill="#DA000C" />
          <rect x="7.4" y="6.8" width="1.2" height="3.2" fill="#F8D800" />
        </>
      );
    case 'xk':
      return (
        <>
          <rect width="16" height="12" fill="#244AA5" />
          <polygon points="8,4 10.6,6.4 8.2,9.2 5.8,6.6" fill="#D0A650" />
          <path d="M5.4 3.2a3.6 2 0 0 1 5.2 0" fill="none" stroke="#FFFFFF" strokeWidth=".85" strokeDasharray=".75 .65" />
        </>
      );
    case 'nu':
      return (
        <>
          <rect width="16" height="12" fill="#FEDD00" />
          <UkCanton />
          <circle cx="3.75" cy="3" r="1.2" fill="#012169" />
          <Star5 cx={3.75} cy={3} r={.95} fill="#FEDD00" />
        </>
      );
    default: {
      const _exhaustive: never = customKey;
      return _exhaustive;
    }
  }
}
