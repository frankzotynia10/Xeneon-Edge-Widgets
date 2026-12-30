' Runs watchdog.js with no console window (Task Scheduler calls this).
' The installed app brings its own node.exe; a git checkout uses the one on the PC.
Set sh = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
dir = fso.GetParentFolderName(WScript.ScriptFullName)
node = fso.GetParentFolderName(dir) & "\node\node.exe"
If Not fso.FileExists(node) Then node = "node"
sh.CurrentDirectory = dir
sh.Run """" & node & """ """ & dir & "\watchdog.js""", 0, False
