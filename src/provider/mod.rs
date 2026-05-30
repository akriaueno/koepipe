pub mod openai;

pub use openai::{
    OpenAiCompatibleTranscriber, REALTIME_WHISPER_MODEL, RealtimeWhisperClient,
    RealtimeWhisperEvent, RealtimeWhisperReader, RealtimeWhisperWriter,
};
