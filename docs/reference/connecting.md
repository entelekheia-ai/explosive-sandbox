# Connecting to Claude Code

The app carries a Claude Code plugin and the command `explosive-sandbox`. "Connect to Claude Code", in the menu and in the settings, lists what it would do
on this Mac and does it after a click. It needs Claude Code 2.1.354 or later.

## The steps

A step that needs nothing says so. Each is read back, and the first that fails stops the rest and says why. What came before it stays, and trying again
goes on from there. When the plugin does not get its options, a new one is taken out again, and one that was there gets its `secure` back; the window says so, or that it
could not be done. A connect that was not done to its end is offered again in the menu, also at the next start, and quitting while a step is at work asks first.

| Step | What it does |
|---|---|
| The plugin's folder | registers `Contents/Resources/marketplace` of the app as the marketplace `entelekheia-explosive-sandbox` |
| The container system | writes `"containerService": "refuse"` in the policy, only when it says `start` and the old plugin does not |
| The plugin | installs `explosive-sandbox@entelekheia-explosive-sandbox` for the user, with `secure` as the old plugin or the one there has it |
| The old plugin | removes `explosive-sandbox@entelekheia`, once the options of the new one were read back and are right |
| This Mac | runs `explosive-sandbox setup`, which starts and downloads nothing |
| The command | links `~/.local/bin/explosive-sandbox` to the command in the app |

Claude Code is asked and told only through its own command, `claude plugin … --json`. The app edits no file of it. `claude` is looked for in `~/.local/bin`,
`/opt/homebrew/bin`, `/usr/local/bin` and `~/.claude/local`, in that order and never in the `PATH`, or it is the file you choose, which is kept. With none, the
window shows two commands to run in a terminal. They install the plugin with its default options, so they do not serve who has an earlier version.

The link is made when nothing is there, or when what is there is a link to this command in an app. Anything else is left as it is.

An app opened from the Dock does not see a `CLAUDE_CONFIG_DIR` set in a shell's profile: it connects the usual configuration, `~/.claude`. When the app was started with that
variable, or with `EXPLOSIVE_SANDBOX_DATA`, the window shows the folders it will work in before the click.

`claude` and the app's command get few of the variables the app was started with: the user, the language, the folder for temporary files, the time zone, the proxies (`HTTP_PROXY`,
`HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY`) and the certificates (`SSL_CERT_FILE`, `SSL_CERT_DIR`, `NODE_EXTRA_CA_CERTS`, `CLAUDE_CODE_CERT_STORE` and the three that start with
`CLAUDE_CODE_CLIENT_`). They also get `EXPLOSIVE_SANDBOX_SECURE`, `EXPLOSIVE_SANDBOX_PLUGIN_SECURE` and `EXPLOSIVE_SANDBOX_CONTAINER_SERVICE`, which can only
ask for less than the policy allows: with one of the first two, the app saves no certificate either.

Sessions that are already open keep what they have until they are opened again. One that has the plugin of this app already, as after an update of the app,
reads it again with `/reload-plugins`. When that warns that the tools would change, `/reload-plugins --force` goes on.

## When it is refused

- **The app will not stay where it is**: on a disk image, on a disk that cannot be written, or in the temporary place from which macOS opens an app that was
  downloaded and not moved. Move it to the Applications folder and open it there.
- **Its signature is not valid**, by the rules of `codesign --verify --deep --strict`, or the app on the disk does not meet what the open one
  asks of its own signature. An app signed ad hoc, as one you build, asks for exactly its own build: after building it again, quit the open one first.
- **An option of the old plugin cannot be read.** Claude Code prints the default for a stored value it does not take, and leaves out an option that the
  installed version does not declare. Neither is taken for the value: nothing is removed, since removing the plugin deletes its options. Set the option again
  with `/plugin` in Claude Code.
- **The policy cannot be read** and there is an old plugin, whose `container_service` may be the stricter.

## A moved app

Claude Code loads the plugin from inside the app, so it stops when the app is moved. When the app starts at another place than the one it was connected
from, it asks Claude Code what is registered, and the menu offers to repair it. The same steps then point the marketplace and the link to the new
place, and the options stay. An app that did not move asks nothing when it starts.

## Taking it out

1. Remove the plugin and its marketplace:

   ```bash
   claude plugin uninstall explosive-sandbox@entelekheia-explosive-sandbox
   ```

   ```bash
   claude plugin marketplace remove entelekheia-explosive-sandbox
   ```
2. Delete the link `~/.local/bin/explosive-sandbox`, and the app.
3. The policy, the journal and the records are in the [data directory](data-directory.md). They stay until you delete them.

## Coming from 0.2.0

The policy, the journal and the queue are used as they are. Connect writes nothing in the policy that 0.2.0 cannot read, and the Permissions tab warns
before it does. The other plugins of the marketplace `entelekheia`
stay. What Connect does not do for you:

- **Rules that name the old tools.** `mcp__plugin_explosive-sandbox_explosive-sandbox__sandbox_run` is now `mcp__explosive-sandbox__sandbox_run`, and so for
  the others. A rule with the old name does not reach the new tool, so a `deny` stops nothing. Those of your own `settings.json`, under
  `permissions` and in the matchers of hooks, are listed with the new names. A pattern is listed when it reaches an old tool and not the new one, and so is a matcher about such tools
  that is no valid pattern. The settings of projects are not searched.
- **The old plugin installed for one project** is named and stays. A `secure` that is on for that project alone is not taken over. Remove it in the project's folder, with
  `claude plugin uninstall explosive-sandbox@entelekheia --scope project`. When it is installed only there, its options cannot be read from
  outside. Connect stops until it is removed, and does not take them over: if `secure` was `true`, turn it on in the new plugin with `/plugin`.
- **Sessions of 0.2.0 that are open** keep that version until they are closed. The window says how many there are.
- **`release/` in the data directory** holds what 0.2.0 downloaded. Once no session of it is open you can delete it.

## Other harnesses

A harness that speaks MCP over standard input and output starts `explosive-sandbox mcp`. The window shows it with its whole path and a button to copy it.
