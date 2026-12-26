import * as React from 'react';

const DeviceFloatWindow = React.lazy(() =>
  import('./tools/DeviceFloatWindow.js').then((m) => ({ default: m.DeviceFloatWindow })),
);

export function renderEditionSurface(surface: string | undefined): React.ReactElement | null {
  if (surface === 'device-float') {
    return <DeviceFloatWindow />;
  }
  return null;
}
