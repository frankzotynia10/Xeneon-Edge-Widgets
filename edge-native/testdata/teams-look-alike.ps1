# A window that looks like a Microsoft Teams meeting to UI Automation but is another program's (this PowerShell's), for
# a live test of edge-native's Teams bridge (src/teams.rs): buttons with the ids and the names that Teams gives its own.
# The bridge must never say or press anything of it. When one of its buttons is pressed, or a key comes while it is in
# front, its title says so and stays that way. Nothing of Teams is in it.
Add-Type -AssemblyName System.Windows.Forms
$form = New-Object Windows.Forms.Form
$form.Text = 'Look-alike meeting | Microsoft Teams'
$form.Width = 500; $form.Height = 120
# In front of every other window, so that it is the first one the bridge would come to.
$form.TopMost = $true
$left = 10
# UI Automation has a control's Name as its AutomationId, and its Text as its name.
foreach ($button in @('microphone-button', 'Mute mic (Ctrl+Shift+M)'), @('hangup-button', 'Leave (Ctrl+Shift+H)')) {
  $b = New-Object Windows.Forms.Button
  $b.Name = $button[0]; $b.Text = $button[1]
  $b.Left = $left; $b.Top = 10; $b.Width = 220; $left += 230
  $b.Add_Click({ param($it) $form.Text = "Pressed: $($it.Name)" })
  $form.Controls.Add($b)
}
$form.KeyPreview = $true
$form.Add_KeyDown({ if (-not $form.Text.StartsWith('Pressed')) { $form.Text = 'A key came' } })
$form.Add_Shown({ $form.Activate() })
[Windows.Forms.Application]::Run($form)
