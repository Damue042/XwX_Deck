// Opt-in WebView check on one connected test iPhone. Only inspect the live frame.
(async () => {
  const checks = [];
  async function waitFor(read, label) {
    for (let i = 0; i < 350; i++) {
      const value = read();
      if (value) return value;
      await new Promise(resolve => setTimeout(resolve, 100));
    }
    const status = document.querySelector('.tp-root')?.innerText.slice(-600) ?? '';
    throw Error(label + ' ' + status);
  }
  const report = {passed: false, checks};
  try {
    (await waitFor(() => document.querySelector('#onboarding-setup .tour-skip'), '首次引导')).click();
    await waitFor(() => !document.querySelector('#onboarding-setup,.tour-root'), '退出引导');
    (await waitFor(() => document.querySelector('.rail [data-page="sync"]'), '同步')).click();
    await waitFor(() => document.querySelector('#page-sync.current #addProfile'), '配置同步');
    checks.push('Opened configuration sync');
    (await waitFor(() => document.querySelector('.rail [data-page="tools"]'), '工具')).click();
    (await waitFor(() => [...document.querySelectorAll('.tp-card')].find(b => b.textContent.includes('文档转 Markdown')), '文档转 Markdown')).click();
    (await waitFor(() => document.querySelector('#tool-panel-excel [aria-label="返回工具"]'), 'Excel 返回')).click();
    checks.push('Opened spreadsheet conversion');
    (await waitFor(() => [...document.querySelectorAll('.tp-card')].find(b => b.textContent.includes('真机调试')), '真机调试')).click();
    const target = await waitFor(() => {
      const rows = [...document.querySelectorAll('.tp-known-row')].filter(b => b.textContent.includes('iOS'));
      if (rows.length > 1) throw Error('请只连接一台测试 iPhone');
      return rows[0] || [...document.querySelectorAll('.tp-option')].find(b => b.textContent.includes('iPhone') && !b.disabled);
    }, 'Windows iPhone 入口');
    target.click();
    checks.push('Windows tools opened the iPhone entry');
    const live = await waitFor(() => document.querySelector('.tp-root[data-view="live"]'), '进入工作台');
    const canvas = await waitFor(() => {
      const c = live.querySelector('canvas');
      return c?.width > 500 && c.height > 500 && !live.querySelector('button[title="主屏幕"]')?.disabled && c;
    }, '等待真机画面');
    report.frameSize = [canvas.width, canvas.height];
    checks.push('Actual handset frames rendered on the packaged WebView canvas');
    live.querySelector('.tp-back').click();
    await waitFor(() => document.querySelector('.tp-root[data-view="choose"]'), '离开镜像');
    report.passed = true;
  } catch (error) {
    report.error = String(error);
  }
  await window.__TAURI__.core.invoke('pilot_smoke_report', {report});
})();
