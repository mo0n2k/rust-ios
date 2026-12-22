# The Workshop catalogue

`index.json` lists the files that the launcher's **Workshop** page offers under **Community**. The files are in `files/`. The launcher reads both from this folder on the `main` branch, checks the size and SHA-256 of every file it downloads, and then checks the file itself. An item that breaks a rule is not shown.

| Kind | File | What it is |
| --- | --- | --- |
| `theme` | `.spicetheme` | The launcher's four colours, a name and a nickname. |
| `save` | `.spicesave` | A player's progress, without their name or IDs. It always becomes a new save, marked as modified. |

## Accepting an item

Players share by opening an issue with the **Share something in the Workshop** form and attaching a `.zip`.

1. Read the name, nickname and description. Turn down anything rude, private or copied, and anything with game files in it.
2. Download the `.zip`. There is no need to unpack it.
3. Check and add it from the repo's folder:

   ```sh
   python dev-scripts/workshop-add.py path/to/file.zip --about "One line about it"
   ```

   It refuses files that the launcher would refuse. The name and nickname come from the file. Change them with `--name` and `--author`, or pick another id with `--id`. The same id again replaces that item, and the launcher then offers an update.
4. Try the item in the launcher: take it out of the `.zip` and drop it on the window.
5. Commit `docs/workshop` and push it to `main`. Launchers see it within about an hour.
6. Close the issue with a thank you.

## Other commands

* `python dev-scripts/workshop-add.py --remove <id>` takes an item out. Players who added it keep it.
* `python dev-scripts/workshop-add.py --check` checks the whole catalogue. `cargo test` does too.

Always use the script to change the files here. A changed file no longer matches its SHA-256, and the launcher then refuses it.
