' Displays a simple message after a successful Repair to inform the user
' that no reboot is required.

Function ShowRepairComplete()
    Dim msg
    msg = "Pyrovision Engine repair completed successfully. No reboot is required."
    MsgBox msg, vbInformation + vbOKOnly, "Pyrovision Engine Repair"
    ShowRepairComplete = 0
End Function

