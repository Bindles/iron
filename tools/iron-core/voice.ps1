# One-shot offline en-US recognizer. The self-test supplies its own audio.
param([switch] $SelfTest)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Speech
$commands = [string[]]@("filter square and sum", "filter negative", "filter positive", "square", "sum", "undo")
$culture = [Globalization.CultureInfo]::GetCultureInfo("en-US")
$engine = [System.Speech.Recognition.SpeechRecognitionEngine]::new($culture)
$grammar = [System.Speech.Recognition.GrammarBuilder]::new()
$grammar.Culture = $culture
$grammar.Append([System.Speech.Recognition.Choices]::new($commands))
$engine.LoadGrammar([System.Speech.Recognition.Grammar]::new($grammar))
try {
  if ($SelfTest) {
    $voice = [System.Speech.Synthesis.SpeechSynthesizer]::new()
    try {
      foreach ($command in $commands) {
        $audio = [System.IO.MemoryStream]::new()
        try {
          $voice.SetOutputToWaveStream($audio)
          $voice.Speak($command)
          $voice.SetOutputToNull()
          $audio.Position = 0
          $engine.SetInputToWaveStream($audio)
          $heard = $engine.Recognize()
          if ($heard.Text -ne $command) { throw "Command mismatch for $command" }
          $heard.Text
        } finally { $engine.SetInputToNull(); $audio.Dispose() }
      }
    } finally { $voice.Dispose() }
  } else {
    $engine.SetInputToDefaultAudioDevice()
    $heard = $engine.Recognize([TimeSpan]::FromSeconds(8))
    if ($null -eq $heard) { throw "No command heard" }
    $heard.Text
  }
} finally { $engine.Dispose() }
