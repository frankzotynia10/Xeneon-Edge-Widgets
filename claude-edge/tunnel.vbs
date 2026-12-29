' Keeps the SSH connection of connect-machine.ps1 open, without a window: when it ends, tries again in 15 seconds.
If WScript.Arguments.Count <> 1 Then WScript.Quit 1
Set sh = CreateObject("WScript.Shell")
cmd = "ssh.exe -N -T -o BatchMode=yes -o ConnectTimeout=10 -o ExitOnForwardFailure=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=3 -R 127.0.0.1:6795:127.0.0.1:6795 " & WScript.Arguments(0)
Do
  sh.Run cmd, 0, True
  WScript.Sleep 15000
Loop
