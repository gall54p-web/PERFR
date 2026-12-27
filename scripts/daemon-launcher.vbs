' =====================================================================
' PerfMan - launcher DAEMON TERSEMBUNYI.
' Dipakai oleh Task Scheduler (dipasang scripts\install-task.ps1):
' menjalankan "perfman.exe daemon" TANPA jendela konsol apa pun
' (angka 0 pada Run() = hidden; False = tidak menunggu selesai).
' File ini harus tetap berada di dalam folder "scripts" sebelah
' perfman.exe (root paket), karena path exe dihitung relatif ke sini.
' =====================================================================
Dim fso, shell, root, exePath
Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")

' file ini berada di <root>\scripts\, jadi dua level ke atas = root paket
root = fso.GetParentFolderName(fso.GetParentFolderName(WScript.ScriptFullName))
exePath = fso.BuildPath(root, "perfman.exe")

If Not fso.FileExists(exePath) Then
    MsgBox "perfman.exe tidak ditemukan di:" & vbCrLf & exePath & _
           vbCrLf & vbCrLf & _
           "Pastikan file ini tetap berada di dalam folder 'scripts' " & _
           "pada paket PerfMan.", vbCritical, "PerfMan Daemon"
    WScript.Quit 1
End If

shell.Run """ & exePath & """ daemon", 0, False
