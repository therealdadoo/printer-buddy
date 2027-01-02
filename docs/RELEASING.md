# Publishing a version

How it works: the app reads one small file, `latest.json`, from the newest release on GitHub: at the start, and once a
day. If that names a newer version, the app says so, and installs it when the user clicks the button. It only starts an
installer, or takes over a package, that was signed with the project's own key for exactly that version. While `publish.json` is empty, the app
contacts nobody.

## Once, before the first public version

1. Make the key, on a computer that you trust and outside this folder:

       npx @tauri-apps/cli signer generate -w printer-buddy-update.key

   It asks for a password. Keep the file `printer-buddy-update.key` and the password in two safe places, such as a
   password manager and a USB drive. **Whoever has both can send a program to every user. If you lose them, no copy that is
   already installed can be updated any more:** its users then have to load the next version by hand.
2. Fill in `publish.json`: the address of the repository, and as `update_key` the text of
   `printer-buddy-update.key.pub`. Both are meant to be public. The report form uses the same address.
3. In the repository on GitHub, under Settings > Secrets and variables > Actions, add `UPDATE_PRIVATE_KEY` (the text of
   `printer-buddy-update.key`) and `UPDATE_KEY_PASSWORD`.
4. The repository must be public: the app has no account to read a private one.
5. Switch on two-factor authentication for the account.
6. Under Settings > Advanced Security, switch on Dependabot alerts and security updates, and secret scanning with push protection.
7. Under Settings > General > Releases, switch on immutable releases, so that nobody can exchange a file of a published one.
8. Protect the branch `main` and tags that begin with `v`: no forced pushes, no deletion, and the checks must pass first.

Copies made before step 2 have no address. Their users install the first public version by hand, once.

## For every version

1. `python3 tools/release.py version 0.3.0` writes the version into all files.
2. Write what is new under `## 0.3.0` in `CHANGELOG.md`, for users. The app shows this text.
3. Security: run `cargo audit`, and `npm audit` in `app`. Run `python3 tools/third_party.py`. Did anything new that reads files or messages from outside get limits
   and a test with harmful input?
4. Run the tests, then `python3 tools/release.py check`, and commit.
5. Push the commit to `main`, and wait until all checks have passed for it, also `interface`. On GitHub, open Actions > Release > "Run workflow", and choose `main`. (Or push a tag:
   `git tag v0.3.0`.) `.github/workflows/release.yml` builds, signs and checks the installer for Windows and the packages for
   Linux, opens the installed app on clean systems (Windows, and two versions of Ubuntu), and makes a **draft** on the page of releases. GitHub makes the tag when the draft is published.
6. Load the installer and a package from the draft and try them. Then press "Publish release". From then on the app finds it.
   Leave "Set as a pre-release" off, also for a beta: the app does not see pre-releases.

Without GitHub's build machine: build the installer as in DEVELOPING.md and the packages with `sh tools/linux.sh`, set `TAURI_SIGNING_PRIVATE_KEY_PATH` and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, run `python3 tools/release.py pack <installer> <deb> <rpm> <AppImage>`, and add the files of the folder
`release` to a new release named `v0.3.0`.

## Linux

The app that was installed from a package fetches the next package of the same kind, and the system asks for the password of an
administrator before it is installed. An AppImage replaces its own file, so it must be in a folder that the user can write to.
The container in `tools/linux.sh` decides how old a system may be. Take the next Ubuntu LTS there when this one gets no more repairs.

## If a version is bad

Publish a higher version with the fault repaired: the app never goes back to a lower one. Until that is out, delete the bad
release, or mark it as a pre-release. The one before is then the newest again, and nobody else is offered the bad one.

## What this signature is not

It lets the app trust its own updates. Windows does not know it: whoever loads the installer with a browser still sees the
warning of SmartScreen, until the installer has a certificate for Windows as well.
