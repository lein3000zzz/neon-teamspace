import { describe, expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'

const root = resolve(import.meta.dir, '../..')
const PAGES = 'docs/src/content/docs'

/** A shell code block: its file, the line of its first command and its lines. */
interface Block {
  file: string
  start: number
  lines: string[]
}

/** The languages of the code blocks whose lines are commands to paste into a shell. */
const SHELL = /^(sh|bash|shell|zsh)$/

/** A command that downloads a release's Compose archive with curl. */
const ARCHIVE_DOWNLOAD = /\bcurl\b.*neon-teamspace-compose-/

/** A pipe, but not the `||` of a command that runs when the one before it failed. */
const PIPE = /(^|[^|])\|([^|]|$)/

/** Whether a line of `run` and then `rest` closes a code block that `fence` opened. */
function closes(fence: string, run: string, rest: string): boolean {
  return run[0] === fence[0] && run.length >= fence.length && rest.trim() === ''
}

/** The shell code blocks of `text`, the Markdown of `file`. */
function shellBlocks(file: string, text: string): Block[] {
  const blocks: Block[] = []
  let fence: string | undefined
  let block: Block | undefined
  for (const [index, line] of text.split('\n').entries()) {
    const marker = /^\s*(`{3,}|~{3,})(.*)$/.exec(line)
    if (fence === undefined) {
      if (marker === null) continue
      fence = marker[1]
      if (SHELL.test(marker[2].trim())) block = { file, start: index + 2, lines: [] }
    } else if (marker !== null && closes(fence, marker[1], marker[2])) {
      if (block !== undefined) blocks.push(block)
      fence = undefined
      block = undefined
    } else {
      block?.lines.push(line)
    }
  }
  return blocks
}

/**
 * What in `block` runs, or reads, a download of the Compose archive that failed: a pipe from
 * curl, which tar takes for an empty archive on macOS, or a later command of the block that is
 * not joined to the download with `&&`, which runs after curl's error and ends on its own.
 */
function afterAFailedDownload(block: Block): string[] {
  const lines = block.lines.slice()
  while (lines.length > 0 && lines[lines.length - 1].trim() === '') lines.pop()
  const found: string[] = []
  for (const [index, line] of lines.entries()) {
    if (!ARCHIVE_DOWNLOAD.test(line)) continue
    if (PIPE.test(line)) found.push(`${block.file}:${block.start + index}: pipes the download into another command`)
    for (let next = index + 1; next < lines.length; next++) {
      if (!/(&&|\\)\s*$/.test(lines[next - 1])) {
        found.push(`${block.file}:${block.start + next}: runs even when the download failed`)
      }
    }
  }
  return found
}

describe('afterAFailedDownload', () => {
  const url = 'https://example.com/releases/download/v1.2.3/neon-teamspace-compose-1.2.3.tar.gz'

  test('finds a download piped into tar, and the commands after it', () => {
    const [block] = shellBlocks(
      'install.md',
      ['```sh', `curl -fsSL ${url} | tar -xz --strip-components=1`, 'cp a b', '```'].join('\n'),
    )

    expect(afterAFailedDownload(block)).toEqual([
      'install.md:2: pipes the download into another command',
      'install.md:3: runs even when the download failed',
    ])
  })

  test('finds a command that does not wait for the download', () => {
    const [block] = shellBlocks(
      'install.md',
      [
        'Start:',
        '',
        '```sh',
        'mkdir neon && cd neon',
        `curl -fsSLO ${url} &&`,
        '  tar -xzf neon-teamspace-compose-1.2.3.tar.gz &&',
        '  cp a b',
        'docker compose up -d',
        '```',
      ].join('\n'),
    )

    expect(afterAFailedDownload(block)).toEqual(['install.md:8: runs even when the download failed'])
  })

  test('passes a download that every later command waits for', () => {
    const [block] = shellBlocks(
      'upgrading.md',
      [
        '```bash',
        'cd neon',
        `curl -fsSLO ${url} &&`,
        '  tar -xzf neon-teamspace-compose-1.2.3.tar.gz --strip-components=1 &&',
        '  docker compose \\',
        '    up -d',
        '',
        '```',
      ].join('\n'),
    )

    expect(afterAFailedDownload(block)).toEqual([])
  })

  test('reads only shell blocks, to the fence that closes them', () => {
    const blocks = shellBlocks(
      'page.md',
      ['````md', '```sh', `curl ${url} | tar -xz`, '```', '````', '```yaml', 'curl: x', '```'].join('\n'),
    )

    expect(blocks).toEqual([])
  })
})

describe("the commands that download a release's Compose archive", () => {
  const pages = [...new Bun.Glob('**/*.{md,mdx}').scanSync(join(root, PAGES))]
  const files = ['README.md', ...pages.map((page) => `${PAGES}/${page}`)]
  const downloads = files
    .flatMap((file) => shellBlocks(file, readFileSync(join(root, file), 'utf8')))
    .filter((block) => block.lines.some((line) => ARCHIVE_DOWNLOAD.test(line)))

  test('are in the README and on the install page', () => {
    expect(downloads.map((block) => block.file)).toEqual(
      expect.arrayContaining(['README.md', `${PAGES}/self-hosting/install.md`]),
    )
  })

  test('run nothing after a failed download', () => {
    expect(downloads.flatMap(afterAFailedDownload)).toEqual([])
  })
})
