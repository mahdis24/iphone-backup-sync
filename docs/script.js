/**
 * iPhone Backup Sync - Landing Page Interactive Script
 * Features:
 * 1. Two-state accessible dark/light theme switch respecting system preference
 * 2. Dynamic GitHub latest release asset fetcher with graceful fallbacks
 * 3. Dynamic GitHub star count fetcher
 * 4. Accessible Copy-to-Clipboard with Invoker Command & fallback support
 * 5. Mobile navigation drawer toggle
 */

;(function () {
  'use strict'

  // ---------------------------------------------------------------------------
  // 1. Two-State Theme Toggle (Modern Web Guidance)
  // ---------------------------------------------------------------------------
  const colorSchemeMeta = document.querySelector('meta[name="color-scheme"]')
  const themeToggleBtn = document.getElementById('theme-toggle')
  const darkMediaQuery = window.matchMedia('(prefers-color-scheme: dark)')

  function getSystemPreference() {
    return darkMediaQuery.matches ? 'dark' : 'light'
  }

  function getCurrentlyRenderedScheme() {
    const stored = getStoredTheme()
    return stored ? stored : getSystemPreference()
  }

  function getStoredTheme() {
    try {
      const value = localStorage.getItem('color-scheme')
      return value === 'dark' || value === 'light' ? value : null
    } catch {
      return null
    }
  }

  function setStoredTheme(theme) {
    try {
      if (theme) {
        localStorage.setItem('color-scheme', theme)
      } else {
        localStorage.removeItem('color-scheme')
      }
    } catch {
      // Storage access may throw in restricted sandboxes
    }
  }

  function applyTheme(storedTheme) {
    if (colorSchemeMeta) {
      colorSchemeMeta.content = storedTheme ? storedTheme : 'light dark'
    }
    if (themeToggleBtn) {
      const current = storedTheme ? storedTheme : getSystemPreference()
      const next = current === 'dark' ? 'light' : 'dark'
      themeToggleBtn.setAttribute('aria-label', `Switch to ${next} theme`)
      themeToggleBtn.setAttribute('title', `Switch to ${next} theme`)
    }
  }

  function toggleTheme() {
    const currentRendered = getCurrentlyRenderedScheme()
    const target = currentRendered === 'dark' ? 'light' : 'dark'
    const system = getSystemPreference()

    // If target equals system preference, user is undoing override: clear storage
    if (target === system) {
      setStoredTheme(null)
      applyTheme(null)
    } else {
      setStoredTheme(target)
      applyTheme(target)
    }
  }

  if (themeToggleBtn) {
    themeToggleBtn.addEventListener('click', toggleTheme)
  }

  // Handle cross-tab sync
  window.addEventListener('storage', (event) => {
    if (event.key === 'color-scheme') {
      applyTheme(getStoredTheme())
    }
  })

  // Handle system preference changes
  darkMediaQuery.addEventListener('change', () => {
    const stored = getStoredTheme()
    applyTheme(stored)
  })

  // Initial setup for button labels
  applyTheme(getStoredTheme())

  // ---------------------------------------------------------------------------
  // 2. Dynamic GitHub Latest Release Asset Fetcher
  // ---------------------------------------------------------------------------
  const REPO_OWNER = 'mahdis24'
  const REPO_NAME = 'iphone-backup-sync'
  const RELEASES_API_URL = `https://api.github.com/repos/${REPO_OWNER}/${REPO_NAME}/releases/latest`
  const REPO_API_URL = `https://api.github.com/repos/${REPO_OWNER}/${REPO_NAME}`

  const primaryDownloadBtn = document.getElementById('primary-download-btn')
  const footerDownloadBtn = document.getElementById('footer-download-btn')
  const releaseMetaText = document.getElementById('release-meta-text')
  const footerReleaseMeta = document.getElementById('footer-release-meta')
  const verifyReleaseLink = document.getElementById('verify-release-link')
  const verifyReleaseLabel = document.getElementById('verify-release-label')
  const verifyFallbackReleaseLink = document.getElementById(
    'verify-fallback-release-link'
  )
  const verifyHashRow = document.getElementById('verify-hash-row')
  const verifyHashFallback = document.getElementById('verify-hash-fallback')
  const verifyAssetName = document.getElementById('verify-asset-name')
  const verifySha256Code = document.getElementById('verify-sha256-code')
  const verifyPsCommand = document.getElementById('verify-ps-command')

  function isTrustedReleaseUrl(rawUrl, allowObjectHost = false) {
    if (typeof rawUrl !== 'string') return false
    try {
      const parsed = new URL(rawUrl)
      if (parsed.protocol !== 'https:') return false
      if (parsed.hostname === 'github.com') {
        const prefix = `/${REPO_OWNER}/${REPO_NAME}/releases`
        return (
          parsed.pathname === prefix ||
          parsed.pathname.startsWith(`${prefix}/`)
        )
      }
      return allowObjectHost && parsed.hostname === 'objects.githubusercontent.com'
    } catch {
      return false
    }
  }

  function extractValidSha256(digest) {
    if (typeof digest !== 'string') return null
    const match = digest.trim().match(/^sha256:([a-f0-9]{64})$/i)
    return match ? match[1].toLowerCase() : null
  }

  function sanitizeInstallerFilename(name) {
    if (typeof name !== 'string') return null
    const trimmed = name.trim()
    if (!/^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/.test(trimmed)) return null
    if (trimmed.includes('..')) return null
    const lower = trimmed.toLowerCase()
    if (!lower.endsWith('.exe') && !lower.endsWith('.msi')) return null
    return trimmed
  }

  function formatBytes(bytes) {
    if (!bytes || bytes <= 0) return ''
    const sizes = ['B', 'KB', 'MB', 'GB']
    const i = Math.floor(Math.log(bytes) / Math.log(1024))
    return `${(bytes / Math.pow(1024, i)).toFixed(1)} ${sizes[i]}`
  }

  async function fetchLatestRelease() {
    try {
      const response = await fetch(RELEASES_API_URL, {
        headers: { Accept: 'application/vnd.github.v3+json' }
      })

      if (!response.ok) return

      const data = await response.json()
      const rawTag = typeof data.tag_name === 'string' ? data.tag_name.trim() : ''
      const tagName = /^v?[A-Za-z0-9._-]{1,32}$/.test(rawTag)
        ? rawTag
        : 'Latest'
      const assets = Array.isArray(data.assets) ? data.assets : []

      // Find Windows installer asset (.exe or .msi)
      const windowsAsset = assets.find((asset) => {
        if (!asset || typeof asset.name !== 'string') return false
        const name = asset.name.toLowerCase()
        return name.endsWith('.exe') || name.endsWith('.msi')
      })

      // Format metadata label
      let metaLabel = tagName
      if (windowsAsset && windowsAsset.size) {
        metaLabel = `${tagName} • ${formatBytes(windowsAsset.size)}`
      }

      if (
        windowsAsset &&
        isTrustedReleaseUrl(windowsAsset.browser_download_url, true)
      ) {
        const downloadUrl = windowsAsset.browser_download_url
        if (primaryDownloadBtn) primaryDownloadBtn.href = downloadUrl
        if (footerDownloadBtn) footerDownloadBtn.href = downloadUrl
        const mobileDlBtn = document.querySelector('.mobile-download-btn')
        if (mobileDlBtn) mobileDlBtn.href = downloadUrl
      }

      if (isTrustedReleaseUrl(data.html_url)) {
        if (verifyReleaseLink) verifyReleaseLink.href = data.html_url
        if (verifyFallbackReleaseLink) {
          verifyFallbackReleaseLink.href = data.html_url
        }
      }

      if (verifyReleaseLabel) {
        verifyReleaseLabel.textContent =
          tagName !== 'Latest'
            ? `Verify ${tagName} download on GitHub Releases`
            : 'Verify this download (SHA-256 on GitHub Releases)'
      }

      const safeAssetName = windowsAsset
        ? sanitizeInstallerFilename(windowsAsset.name)
        : null
      if (safeAssetName) {
        if (verifyAssetName) verifyAssetName.textContent = safeAssetName
        if (verifyPsCommand) {
          verifyPsCommand.textContent = `Get-FileHash "$HOME\\Downloads\\${safeAssetName}" -Algorithm SHA256`
        }
      }

      const sha256 = windowsAsset
        ? extractValidSha256(windowsAsset.digest)
        : null
      if (sha256 && verifySha256Code && verifyHashRow) {
        verifySha256Code.textContent = sha256
        verifyHashRow.hidden = false
        if (verifyHashFallback) verifyHashFallback.hidden = true
      }

      if (releaseMetaText) releaseMetaText.textContent = metaLabel
      if (footerReleaseMeta) footerReleaseMeta.textContent = metaLabel
    } catch {
      // Gracefully silent fallback to default GitHub releases link
    }
  }

  // ---------------------------------------------------------------------------
  // 3. Dynamic GitHub Stars Count Fetcher
  // ---------------------------------------------------------------------------
  function formatStarCount(stars) {
    if (stars >= 1000) {
      return `★ ${(stars / 1000).toFixed(1)}k`
    }
    return `★ ${stars}`
  }

  async function fetchRepoStars() {
    const starBadges = document.querySelectorAll('.github-stars')
    if (starBadges.length === 0) return
    try {
      const response = await fetch(REPO_API_URL, {
        headers: { Accept: 'application/vnd.github.v3+json' }
      })

      if (!response.ok) return

      const data = await response.json()
      if (typeof data.stargazers_count === 'number') {
        const formatted = formatStarCount(data.stargazers_count)
        starBadges.forEach((badge) => {
          badge.textContent = formatted
        })
      }
    } catch {
      // Keep static text if request fails or rate-limited
    }
  }

  // ---------------------------------------------------------------------------
  // 4. Accessible Copy-to-Clipboard (Modern Web Guidance)
  // ---------------------------------------------------------------------------
  const timers = new WeakMap()
  let lastMessage = ''

  function report(button, ok) {
    const tip = button.nextElementSibling
    if (!tip) return

    clearTimeout(timers.get(button))
    button.removeAttribute('data-copied')
    button.removeAttribute('data-failed')

    let message = ok ? 'Copied!' : 'Copy failed'
    if (message === lastMessage) message += '\u00A0'
    lastMessage = message

    tip.textContent = ''
    void button.offsetWidth // Restart CSS transition

    button.setAttribute(ok ? 'data-copied' : 'data-failed', '')
    requestAnimationFrame(() => {
      tip.textContent = message
    })

    timers.set(
      button,
      setTimeout(() => {
        button.removeAttribute('data-copied')
        button.removeAttribute('data-failed')
        tip.textContent = ''
      }, 2000)
    )
  }

  function legacyCopy(text) {
    const field = Object.assign(document.createElement('textarea'), {
      value: text
    })
    field.setAttribute('readonly', '')
    field.style.cssText = 'position:fixed;inset-block-start:0;opacity:0'
    document.body.append(field)
    field.select()
    try {
      return document.execCommand('copy')
    } catch {
      return false
    } finally {
      field.remove()
    }
  }

  async function copyTextFromTarget(button, target) {
    if (!target) return
    const text =
      target.matches('input, textarea') ? target.value : target.innerText.trim()

    if (!text) return

    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(text)
      } else {
        if (!legacyCopy(text)) throw new Error('Legacy copy failed')
      }
      report(button, true)
    } catch {
      report(button, false)
    }
  }

  // Native Invoker Commands detection
  if ('CommandEvent' in window) {
    document.addEventListener(
      'command',
      (event) => {
        if (event.command && event.command.startsWith('--copy')) {
          copyTextFromTarget(event.source, event.target)
        }
      },
      true
    )
  } else {
    // Click fallback for browsers without Invoker Commands support
    document.addEventListener('click', (event) => {
      const button = event.target.closest('button[command^="--copy"]')
      if (!button) return
      const targetId = button.getAttribute('commandfor')
      if (!targetId) return
      const target = document.getElementById(targetId)
      if (target) copyTextFromTarget(button, target)
    })
  }

  // ---------------------------------------------------------------------------
  // 5. Mobile Navigation Menu Toggle
  // ---------------------------------------------------------------------------
  const mobileToggleBtn = document.getElementById('mobile-toggle')
  const siteNav = document.getElementById('site-nav')

  if (mobileToggleBtn && siteNav) {
    mobileToggleBtn.addEventListener('click', () => {
      const isOpen = siteNav.classList.toggle('is-open')
      mobileToggleBtn.setAttribute('aria-expanded', String(isOpen))
    })

    // Close mobile nav when clicking a link
    siteNav.querySelectorAll('.nav-link').forEach((link) => {
      link.addEventListener('click', () => {
        siteNav.classList.remove('is-open')
        mobileToggleBtn.setAttribute('aria-expanded', 'false')
      })
    })

    // Close when clicking outside
    document.addEventListener('click', (event) => {
      if (
        siteNav.classList.contains('is-open') &&
        !siteNav.contains(event.target) &&
        !mobileToggleBtn.contains(event.target)
      ) {
        siteNav.classList.remove('is-open')
        mobileToggleBtn.setAttribute('aria-expanded', 'false')
      }
    })

    // Close when pressing Escape key
    document.addEventListener('keydown', (event) => {
      if (event.key === 'Escape' && siteNav.classList.contains('is-open')) {
        siteNav.classList.remove('is-open')
        mobileToggleBtn.setAttribute('aria-expanded', 'false')
        mobileToggleBtn.focus()
      }
    })

    // Close mobile nav automatically on viewport expansion to desktop
    const desktopMedia = window.matchMedia('(min-width: 861px)')
    desktopMedia.addEventListener('change', (e) => {
      if (e.matches && siteNav.classList.contains('is-open')) {
        siteNav.classList.remove('is-open')
        mobileToggleBtn.setAttribute('aria-expanded', 'false')
      }
    })
  }

  // ---------------------------------------------------------------------------
  // 6. Interactive Demo Video Playback
  // ---------------------------------------------------------------------------
  const videoWrapper = document.querySelector('.preview-video-wrapper')
  const demoVideo = document.getElementById('demo-video')
  const playBtn = document.getElementById('video-play-btn')

  if (demoVideo && playBtn && videoWrapper) {
    let lastToggleTime = 0

    function togglePlayback(e) {
      if (e && typeof e.preventDefault === 'function') {
        e.preventDefault()
      }

      const now = Date.now()
      if (now - lastToggleTime < 300) {
        return
      }
      lastToggleTime = now

      if (demoVideo.paused) {
        demoVideo.play().catch(() => {})
      } else {
        demoVideo.pause()
      }
    }

    playBtn.addEventListener('click', (e) => {
      e.stopPropagation()
      togglePlayback(e)
    })

    demoVideo.addEventListener('click', (e) => {
      // Allow interacting with native control bar at the bottom
      if (demoVideo.hasAttribute('controls')) {
        const rect = demoVideo.getBoundingClientRect()
        const clickY = e.clientY - rect.top
        if (clickY > rect.height - 56) {
          return
        }
      }
      togglePlayback(e)
    })

    demoVideo.addEventListener('play', () => {
      videoWrapper.classList.add('is-playing')
      playBtn.setAttribute('aria-label', 'Pause demo video')
    })

    demoVideo.addEventListener('pause', () => {
      videoWrapper.classList.remove('is-playing')
      playBtn.setAttribute('aria-label', 'Play demo video')
    })

    demoVideo.addEventListener('ended', () => {
      videoWrapper.classList.remove('is-playing')
      playBtn.setAttribute('aria-label', 'Play demo video')
    })
  }

  // ---------------------------------------------------------------------------
  // Initialize Background Data
  // ---------------------------------------------------------------------------
  fetchLatestRelease()
  fetchRepoStars()
})()
