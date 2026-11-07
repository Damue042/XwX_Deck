import assert from 'node:assert/strict';
import { resolve } from 'node:path';
import { build } from 'esbuild';
import { JSDOM, VirtualConsole } from 'jsdom';
import { rawTextPlugin } from '../build/raw-text-plugin.mjs';

const bundle = await build({
  stdin: { contents: "export {renderTapViewerHtml} from './src/renderer/trace/viewerHtml';", resolveDir: resolve('.'), loader: 'ts' },
  bundle: true, platform: 'node', format: 'esm', write: false, plugins: [rawTextPlugin], logLevel: 'silent'
});
const { renderTapViewerHtml } = await import('data:text/javascript;base64,' + Buffer.from(bundle.outputFiles[0].text).toString('base64'));
const errors = [];
const console = new VirtualConsole();
console.on('jsdomError', error => errors.push(String(error)));
const dom = new JSDOM(renderTapViewerHtml({mode:'static',state:{sessions:[],traces:[]}}), {
  url:'http://127.0.0.1/',runScripts:'dangerously',pretendToBeVisual:true,virtualConsole:console,
  beforeParse(window){
    window.TextDecoder = TextDecoder;
    window.CSS = {escape: value => String(value).replace(/[^a-zA-Z0-9_-]/g, char => '\\' + char)};
    window.matchMedia = () => ({matches:false,addEventListener(){},removeEventListener(){}});
  }
});
const window = dom.window;
assert.deepEqual(errors,[]);
const wait = ms => new Promise(resolve => setTimeout(resolve,ms));
let pending = [];
let calls = 0;
window.fetch = (url, options) => {
  assert.equal(url,'api/state?compact=1');
  calls++;
  return new Promise((resolve,reject) => {
    pending.push(resolve);
    options.signal.addEventListener('abort',() => reject(Error('aborted')));
  });
};
try {
  window.eval('render = () => {}');
  const first = window.refreshState();
  window.refreshState();
  window.scheduleStateRefresh();
  window.scheduleStateRefresh();
  assert.equal(calls,1,'concurrent refresh calls share one request');
  pending.shift()({ok:true,json:async()=>({sessions:[],traces:[]})});
  assert.equal(await first,true);
  await wait(350);
  assert.equal(calls,2,'a reset during the fetch schedules one trailing refresh');
  pending.shift()({ok:true,json:async()=>({sessions:[],traces:[]})});
  await wait(10);
  window.scheduleStateRefresh();
  window.scheduleStateRefresh();
  window.scheduleStateRefresh();
  await wait(100);
  assert.equal(calls,2,'reset burst waits for its debounce window');
  await wait(250);
  assert.equal(calls,3,'one burst produces one request');
  window.__xwxTraceDispose();
  await wait(350);
  assert.equal(calls,3,'dispose aborts work and prevents trailing requests');
  assert.deepEqual(errors,[]);
  process.stdout.write('PASS compact state, concurrent refresh, trailing reset, debounce and dispose\n');
} finally {
  window.close();
}
