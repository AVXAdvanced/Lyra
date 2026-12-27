## Encrypting

Files in the list can be split into groups, and each group becomes a package of its own:

- Drag a file below the others, or select some and click **Group**. Dragging one of several selected files moves them all.
- Drag files from one group to another to move them.
- **Split all** gives every file its own package, and **Merge all** puts everything back into one.

Click a group's name to change it. **Encrypt N groups** locks them all the same way. To give groups different passwords, point at each in turn and click **Encrypt only this**.

## Decrypting

Drop several `.lyra` files onto the window together and enter the password. It's tried on every locked package, and Lyra asks again for those it doesn't open. Packages locked with one of your [keys](Keys.md) open without asking.

The button shows how many are ready, such as **Decrypt 2 of 3**. Each package is extracted into a folder of its own.

## Both at once

With `.lyra` files and other files in the same list, a switch above the form picks which of them to work on. A `.lyra` file is never encrypted again.
