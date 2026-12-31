// Checks that everyone who wrote a commit in a pull request has signed CLA.md, and records
// new signatures in signatures.json on the cla-signatures branch. It reads the pull request
// through GitHub's API and never runs anything from it.
const VERSION = 1
const PHRASE = 'I have read and sign the PiPup-desktop Contributor Agreement.'
const BRANCH = 'cla-signatures', FILE = 'signatures.json', CHECK = 'Contributor agreement'
const MARK = '<!-- contributor-agreement -->'
const RECORDER = { name: 'Red Dirt Solutions', email: 'support@reddirtsolutions.com.au' }

module.exports = async ({ github, context }) => {
  const { owner, repo } = context.repo
  const issue = context.payload.issue
  if (issue && !issue.pull_request) return
  const pull_number = context.payload.pull_request?.number ?? issue.number
  const comment = context.payload.comment
  const clean = text => (text ?? '').trim().replace(/^>\s*/, '').replace(/\s+/g, ' ')
  const signing = comment && clean(comment.body) === PHRASE
  // other comments change nothing
  if (comment && !signing) return

  const { data: pull } = await github.rest.pulls.get({ owner, repo, pull_number })
  const commits = await github.paginate(github.rest.pulls.listCommits, { owner, repo, pull_number, per_page: 100 })
  const people = new Map([[pull.user.id, pull.user.login]]), problems = []
  for (const { sha, author, commit } of commits) {
    const short = sha.slice(0, 7)
    if (author) people.set(author.id, author.login)
    else problems.push(`The email address of commit ${short} belongs to no GitHub account.`)
    if (/^co-authored-by:/im.test(commit.message)) problems.push(`Commit ${short} has a \`Co-authored-by\` line. Please remove it.`)
  }
  // GitHub lists at most 250 commits
  if (pull.commits > commits.length) problems.push('There are too many commits to check. Please combine them.')
  people.delete(context.payload.repository.owner.id)

  const load = async () => {
    const { data } = await github.rest.repos.getContent({ owner, repo, path: FILE, ref: BRANCH })
    return { sha: data.sha, list: JSON.parse(Buffer.from(data.content, 'base64').toString()) }
  }
  const hasSigned = (list, id) => list.some(s => s.id === id && s.version === VERSION)

  let { sha, list } = await load()
  if (signing && people.has(comment.user.id) && !hasSigned(list, comment.user.id)) {
    for (let attempt = 0; ; attempt++) {
      list.push({ id: comment.user.id, login: comment.user.login, version: VERSION, date: comment.created_at, comment: comment.html_url })
      try {
        await github.rest.repos.createOrUpdateFileContents({
          owner, repo, path: FILE, branch: BRANCH, sha, author: RECORDER, committer: RECORDER,
          message: `Record the agreement of ${comment.user.login}`,
          content: Buffer.from(JSON.stringify(list, null, 2) + '\n').toString('base64'),
        })
        break
      } catch (error) {
        // someone else signed at the same moment
        if (error.status !== 409 || attempt === 3) throw error
        ;({ sha, list } = await load())
      }
    }
  }

  const missing = [...people].filter(([id]) => !hasSigned(list, id)).map(([, login]) => login)
  const done = missing.length === 0 && problems.length === 0
  await github.rest.repos.createCommitStatus({
    owner, repo, sha: pull.head.sha, context: CHECK, state: done ? 'success' : 'failure',
    description: done ? 'Signed by everyone' : missing.length ? `Not signed yet: ${missing.join(', ')}`.slice(0, 140) : 'See the comment',
    target_url: `https://github.com/${owner}/${repo}/blob/main/CLA.md`,
  })

  const body = done
    ? `${MARK}\nThank you. Everyone has signed the contributor agreement.`
    : [MARK, 'Thank you for your contribution. Before it can be merged:', '',
       ...problems.map(p => `- ${p}`),
       ...(missing.length ? [`- ${missing.map(m => '@' + m).join(', ')}: please read the [contributor agreement](https://github.com/${owner}/${repo}/blob/main/CLA.md). It transfers the copyright in your contribution to Red Dirt Solutions. To sign it, post this as a comment:`, '', '```', PHRASE, '```'] : []),
      ].join('\n')
  const comments = await github.paginate(github.rest.issues.listComments, { owner, repo, issue_number: pull_number, per_page: 100 })
  const mine = comments.find(c => c.user.type === 'Bot' && c.body.startsWith(MARK))
  if (mine) {
    if (mine.body !== body) await github.rest.issues.updateComment({ owner, repo, comment_id: mine.id, body })
  } else if (!done) {
    await github.rest.issues.createComment({ owner, repo, issue_number: pull_number, body })
  }
}
