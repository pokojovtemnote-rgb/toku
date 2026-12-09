export const enErrors = {
  "errors.desktopOnly": "This action is available in the Toku desktop app.",
  "errors.generic": "Something went wrong. Please try again.",
  "errors.db": "Could not access the local database.",
  "errors.downloadFailed": "The download failed. Check your connection and try again.",
  "errors.engineInstall": "Could not install the inference engine.",
  "errors.engineNotInstalled": "The inference engine is not installed yet.",
  "errors.engineStop": "Could not stop the inference engine.",
  "errors.ggufIncomplete": "The GGUF file is incomplete.",
  "errors.ggufInvalid": "This file is not a valid GGUF model.",
  "errors.hfAuth": "This repository needs a Hugging Face token.",
  "errors.internal": "An internal error occurred.",
  "errors.invalidModel": "This model cannot be loaded.",
  "errors.memory": "Not enough memory to load this model.",
  "errors.modelNotFound": "Model not found.",
  "errors.network": "The network request failed.",
  "errors.unauthorized": "The request was not authorized.",
} as const;

export type ErrorKey = keyof typeof enErrors;

export const ruErrors: Record<ErrorKey, string> = {
  "errors.desktopOnly": "Это действие доступно в приложении Toku.",
  "errors.generic": "Что-то пошло не так. Попробуйте ещё раз.",
  "errors.db": "Не удалось получить доступ к локальной базе данных.",
  "errors.downloadFailed": "Не удалось скачать файл. Проверьте соединение и повторите попытку.",
  "errors.engineInstall": "Не удалось установить движок инференса.",
  "errors.engineNotInstalled": "Движок инференса ещё не установлен.",
  "errors.engineStop": "Не удалось остановить движок инференса.",
  "errors.ggufIncomplete": "GGUF-файл скачан не полностью.",
  "errors.ggufInvalid": "Этот файл не является корректной GGUF-моделью.",
  "errors.hfAuth": "Для этого репозитория нужен токен Hugging Face.",
  "errors.internal": "Произошла внутренняя ошибка.",
  "errors.invalidModel": "Эту модель нельзя загрузить.",
  "errors.memory": "Недостаточно памяти для загрузки модели.",
  "errors.modelNotFound": "Модель не найдена.",
  "errors.network": "Сетевой запрос не удался.",
  "errors.unauthorized": "Запрос не авторизован.",
};
