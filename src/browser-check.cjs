const { chromium } = require('playwright')
const [url, dir, link, expected] = process.argv.slice(1)
const timeout = setTimeout(() => process.exit(2), 52000)
;(async () => {
  const browser = await chromium.launch(require('fs').existsSync(chromium.executablePath())
    ? { executablePath: chromium.executablePath() } : { channel: 'chrome' })
  try {
    for (const width of [1280, 390]) {
      const ctx = await browser.newContext({ viewport: { width, height: 844 }, serviceWorkers: 'block' })
      await ctx.route('**/*', route => {
        const req = route.request()
        return new URL(req.url()).origin === new URL(url).origin && ['GET','HEAD'].includes(req.method())
          ? route.continue() : route.abort()
      })
      await ctx.routeWebSocket('**/*', ws => ws.close())
      const page = await ctx.newPage()
      let errors = 0
      page.on('pageerror', () => errors++)
      page.on('response', r => { if (r.status() >= 400) errors++ })
      const response = await page.goto(url, { timeout: 10000 })
      if (link) {
        try {
          await page.getByRole('link', {name:link, exact:true}).click({timeout:4000})
          await page.getByText(expected, {exact:true}).first().waitFor({state:'visible',timeout:4000})
          if (new URL(page.url()).origin !== new URL(url).origin) errors++
        } catch { errors++ }
      }
      await page.screenshot({ path: dir + '/' + width + '.png', timeout: 4000 })
      const issues = await page.evaluate(() => ({
        blank: !document.body.innerText.trim() && !document.querySelector('img,canvas,svg,video'),
        overflow: document.documentElement.scrollWidth > innerWidth + 1,
        brokenImage: Array.from(document.images).some(i => i.complete && !i.naturalWidth)
      }))
      const failed = !response?.ok() || errors || Object.values(issues).some(Boolean)
      console.log(width, failed ? 'FAIL' : 'PASS', JSON.stringify({errors,...issues}))
      await ctx.close()
    }
  } finally { await browser.close() }
})().catch(() => { process.exitCode = 1 }).finally(() => clearTimeout(timeout))
